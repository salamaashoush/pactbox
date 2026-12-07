---
title: "Tutorial: Cross-Chain Escrow & SPV Proofs"
description: Master Pact 5 multi-step defpact workflows with step-with-rollback, time-locked refunds, yield/resume, Vitest time-travel and snapshots, 20-chain Merkle SPV proofs in .repl, and resumable CLI cross-chain transfers.
---

# Tutorial: Cross-Chain Escrow & SPV Proofs

Pact 5 treats multi-step, multi-party, and cross-chain workflows as a first-class language primitive: **`defpact`**. Instead of hand-rolling state machines, replay nonces, or trusted third-party bridges, Pact enforces step ordering, rollback semantics, and cryptographic Chainweb SPV (Simple Payment Verification) provenance directly inside the virtual machine.

In this tutorial, you will build and test an atomic two-step KDA escrow with deadline-gated rollback, drive time-travel and snapshot-branching tests in Vitest, run authentic 20-chain Merkle SPV proofs inside `.repl`, and execute & resume real cross-chain KDA transfers from the CLI.

## What You'll Build

```mermaid
sequenceDiagram
  autonumber
  participant Buyer
  participant Vault as Module c: Vault (Chain 0)
  participant Seller
  participant Chain1 as Target Chain (Chain 1)

  Buyer->>Vault: Step 0: (escrow.trade ...) locks KDA + records deadline
  alt Happy Path (Delivery Approved)
    Buyer->>Vault: Step 1: continue(pactId, 1) with BUYER_AUTH
    Vault->>Seller: Releases KDA from keyless c: vault
  else Timeout Rollback (After Deadline)
    Buyer->>Vault: Rollback Step 0: rollback(pactId, 0) with BUYER_AUTH
    Vault->>Buyer: Refunds KDA in full
  end
  Note over Buyer,Chain1: Part 2: Cross-chain yield -> Chainweb Merkle SPV proof -> resume on Chain 1
```

By the end of this tutorial, you will know how to:

1. Structure a two-step `defpact` using `step-with-rollback`, capability-guarded vaults, and `yield` / `resume`.
2. Verify both release and post-deadline rollback branches in `.repl` (`env-mine`, `continue-pact`) and Vitest (`time.advance`, `snapshot`).
3. Boot a real 20-chain Chainweb topology inside `.repl` (`env-chains "twenty" true`, `env-chainweb-mode true`), generate genuine Merkle SPV proofs (`spv-proof`), and redeem them (`continue-pact-with-proof`).
4. Execute and resume live cross-chain KDA transfers from the CLI with `pact account transfer --to-chain` and `--resume`.

## Prerequisites

- The `pact` CLI installed (`pact --version`) — see [Installation](/getting-started/installation).
- Node.js 20+ (or Bun / pnpm) for the Vitest integration suite.

:::tip Try it in the Browser Playground ↗
Want to step through a `defpact` and test `continue-pact` and `env-mine` right away? Open the [Browser Playground ↗](/playground/) to execute `.repl` scripts directly in WebAssembly.
:::

---

## Step 1: Scaffold & Inspect the Two-Step Atomic Escrow

Scaffold the `escrow` starter project:

```bash
pact new escrow --app --template escrow --yes
cd escrow
```

Open `pact/escrow.pact` and inspect how the `trade` `defpact` combines a keyless capability-guarded vault (`c:...`) with `step-with-rollback`:

```pact
  (defcap ESCROW_VAULT ()
    @doc "Internal capability guarding the module's coin vault account."
    true)

  (defcap BUYER_AUTH:bool (escrow-id:string)
    @doc "Authorizes the buyer of escrow ESCROW-ID to release or refund funds."
    (enforce-guard (at 'buyer-guard (read escrows escrow-id))))

  (defun vault-guard:guard ()
    @doc "Capability guard controlling the module's escrow vault in coin."
    (create-capability-guard (ESCROW_VAULT)))

  (defun vault-account:string ()
    @doc "Principal account in coin where active escrow funds are held."
    (create-principal (vault-guard)))
```

Now read the `defpact trade` definition:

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
      ;; Step 0 (execute): lock buyer KDA in the module vault
      (let ((pid (pact-id))
            (vault (vault-account)))
        (enforce (> amount 0.0) "Escrow amount must be positive")
        (enforce (!= buyer seller) "Buyer and seller must be different accounts")
        (enforce (<= (length memo) MAX_MEMO_LENGTH)
          (format "Memo has at most {} characters" [MAX_MEMO_LENGTH]))
        (enforce (validate-principal buyer-guard buyer)
          "Buyer account must match buyer-guard principal")
        (enforce (validate-principal seller-guard seller)
          "Seller account must match seller-guard principal")
        (enforce (> deadline (at 'block-time (chain-data)))
          "Deadline must be in the future")
        (coin.transfer-create buyer vault (vault-guard) amount)
        (insert escrows pid
          { 'pact-id: pid
          , 'buyer: buyer
          , 'buyer-guard: buyer-guard
          , 'seller: seller
          , 'seller-guard: seller-guard
          , 'amount: amount
          , 'memo: memo
          , 'deadline: deadline
          , 'status: STATUS_OPEN })
        (emit-event (ESCROW_OPENED pid buyer seller amount deadline))
        pid)

      ;; Step 0 (rollback): buyer refunds once the deadline has passed
      (let ((pid (pact-id))
            (vault (vault-account)))
        (with-read escrows pid
          { 'buyer := stored-buyer
          , 'amount := stored-amount
          , 'deadline := stored-deadline
          , 'status := status }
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

    ;; Step 1 (execute): buyer approves delivery and releases KDA to the seller
    (step
      (let ((pid (pact-id))
            (vault (vault-account)))
        (with-read escrows pid
          { 'buyer := stored-buyer
          , 'seller := stored-seller
          , 'seller-guard := stored-seller-guard
          , 'amount := stored-amount
          , 'status := status }
          (enforce (= status STATUS_OPEN) "Escrow is not open")
          (with-capability (BUYER_AUTH pid)
            (with-capability (ESCROW_VAULT)
              (install-capability (coin.TRANSFER vault stored-seller stored-amount))
              (coin.transfer-create vault stored-seller stored-seller-guard stored-amount))
            (update escrows pid { 'status: STATUS_RELEASED })
            (emit-event (ESCROW_RELEASED pid stored-buyer stored-seller stored-amount))
            pid)))))
```

### Passing Data Between Steps with `yield` and `resume`

In `escrow.pact`, both steps read persistent state from the `escrows` table so the frontend can list every trade via `/local`. When you also want step 0 to hand a verified object directly to step 1—either on the same chain or across chains—return `(yield { ... })` from step 0 and bind it with `(resume { ... } ...)` in step 1:

```pact
;; Same-chain yield/resume inside a defpact:
(step
  (let ((receipt { 'amount: amount, 'seller: seller }))
    (yield receipt)))

(step
  (resume { 'amount := amount, 'seller := seller }
    ;; `amount` and `seller` are cryptographically bound to step 0's execution
    ...))
```

When `(yield receipt target-chain)` includes a second argument (`target-chain:string`), Chainweb binds the object to a cross-chain **SPV provenance** so only `target-chain` can `resume` it (you will test this live in Step 3).

**What just happened?**

- `(pact-id)` equals the transaction hash of step 0 and uniquely keys the escrow row—zero manual counters or nonce replay logic needed.
- Because the vault is protected by `(create-capability-guard (ESCROW_VAULT))`, funds can **only** leave the vault through step 1 (release to seller) or step 0 rollback (refund to buyer after `deadline`).
- Once step 1 runs **or** step 0 rolls back, Pact permanently marks the `defpact` finished so it can never be double-released or refunded after release.

---

## Step 2: Test Completion & Timeout Rollback in `.repl` and Vitest

### 1. Native `.repl` Execution (`env-mine` & `continue-pact`)

Open `pact/escrow.repl` and inspect how both paths are verified:

```pact
;; Happy path: release step 1 (rollback = false)
(begin-tx "Buyer releases escrow in step 1")
(use escrow.escrow)
(env-sigs
  [ { "key": "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca"
    , "caps": [(BUYER_AUTH TRADE_1)] } ])
(expect "continue-pact step 1 returns pact id" TRADE_1
  (continue-pact 1 false TRADE_1))
(commit-tx)
```

For the timeout path, the test first proves that rolling back before the deadline fails, then calls `(env-mine 5)` to advance block time by 150 seconds (5 blocks × 30 seconds) before rolling back step 0 (`rollback = true`):

```pact
(begin-tx "Rollback before deadline is rejected")
(use escrow.escrow)
(env-sigs
  [ { "key": "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca"
    , "caps": [(BUYER_AUTH TRADE_2)] } ])
(expect-failure "cannot refund before deadline" "Cannot refund before deadline"
  (continue-pact 0 true TRADE_2))
(rollback-tx)

;; Advance chain block-time past the 2-minute deadline (5 blocks * 30s = 150s).
(env-mine 5)

(begin-tx "Rollback after deadline refunds buyer")
(use escrow.escrow)
(env-sigs
  [ { "key": "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca"
    , "caps": [(BUYER_AUTH TRADE_2)] } ])
(expect "rollback step 0 returns pact id" TRADE_2
  (continue-pact 0 true TRADE_2))
(commit-tx)
```

Run the `.repl` suite:

```bash
pact test --repl
```

### 2. Vitest Integration Testing with `time.advance(...)` and `snapshot`

Open `tests/escrow.test.ts`. Notice how `pact codegen` generates typed `.pact.trade`, `.pact.trade.continue(pactId, 1)`, and `.pact.trade.rollback(pactId, 0)` builders, while `@pact-toolbox/vitest` injects `{ accounts, client, network, time, snapshot }`:

```ts
    const earlyCmd = alice.sign(
      escrow.pact.trade
        .rollback(pactId, 0)
        .signer(alice.keysetKey, [coin.cap.GAS(), escrow.cap.BUYER_AUTH(pactId)])
        .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
        .build(network),
    );
    const [earlyDesc] = await client.send(earlyCmd);
    const earlyRes = await client.listen(earlyDesc!);
    expect(earlyRes).toFail("Cannot refund before deadline");

    // Jump the local Chainweb block clock forward by 120 seconds and seal a round
    await time.advance(120);

    const refundCmd = alice.sign(
      escrow.pact.trade
        .rollback(pactId, 0)
        .signer(alice.keysetKey, [coin.cap.GAS(), escrow.cap.BUYER_AUTH(pactId)])
        .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
        .build(network),
    );
    const [refundDesc] = await client.send(refundCmd);
    const refundRes = await client.listen(refundDesc!);
    expect(refundRes).toSucceed();
    expect(refundRes).toEmit(escrow.event.ESCROW_REFUNDED);
```

You can also branch off a single opened escrow using the `snapshot` fixture to test **both** release and timeout-refund from identical initial state without duplicating setup transactions:

```ts
test("branches release and timeout-refund from one snapshotted escrow", async ({
  accounts,
  client,
  network,
  time,
  snapshot,
}) => {
  const alice = accounts.alice!;
  const bob = accounts.bob!;

  const vaultRead = await client.local(
    escrow.vaultAccount().meta({ chainId: CHAIN, sender: alice.account }).build(network),
    { preflight: false, signatureVerification: false },
  );
  if (vaultRead.result.status !== "success") throw new Error("Failed to read vault");
  const vault = vaultRead.result.data;

  const amount = decimal("10.0");
  const deadline = timeFromNow(60, new Date(time.now()));

  // Open one escrow on chain 0
  const openCmd = alice.sign(
    escrow.pact
      .trade(
        alice.account,
        keyset([alice.keysetKey]),
        bob.account,
        keyset([bob.keysetKey]),
        amount,
        "Snapshot branch test",
        deadline,
      )
      .signer(alice.keysetKey, [coin.cap.GAS(), coin.cap.TRANSFER(alice.account, vault, amount)])
      .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
      .build(network),
  );
  const [openDesc] = await client.send(openCmd);
  const openRes = await client.listen<string>(openDesc!);
  expect(openRes).toSucceed();
  if (openRes.result.status !== "success") throw new Error("Open failed");
  const pactId = openRes.result.data;

  // Capture chain state + clock right after step 0
  const snapId = await snapshot.take();

  // Branch A: buyer releases to seller in step 1
  const releaseCmd = alice.sign(
    escrow.pact.trade
      .continue(pactId, 1)
      .signer(alice.keysetKey, [coin.cap.GAS(), escrow.cap.BUYER_AUTH(pactId)])
      .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
      .build(network),
  );
  const [relDesc] = await client.send(releaseCmd);
  expect(await client.listen(relDesc!)).toSucceed();

  // Rewind to the exact open-escrow snapshot
  await snapshot.revert(snapId);

  // Branch B: advance clock past deadline and roll back step 0
  await time.advance(90);
  const refundCmd = alice.sign(
    escrow.pact.trade
      .rollback(pactId, 0)
      .signer(alice.keysetKey, [coin.cap.GAS(), escrow.cap.BUYER_AUTH(pactId)])
      .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
      .build(network),
  );
  const [refDesc] = await client.send(refundCmd);
  expect(await client.listen(refDesc!)).toEmit(escrow.event.ESCROW_REFUNDED);
});
```

Run both test suites together:

```bash
pact test
```

**What just happened?**

- `time.advance(120)` shifted the leased Chainweb worker's block clock, mined a round so `(at 'block-time (chain-data))` reflected the new timestamp, and synchronized `network.clock` automatically.
- `snapshot.take()` and `snapshot.revert(snapId)` saved and restored both chain state and clock offset in memory in milliseconds—letting you verify mutually exclusive `defpact` outcomes cleanly.

---

## Step 3: Build & Test a 20-Chain Cross-Chain SPV Transfer in `.repl`

Now let's go multi-chain across the full **20-chain Chainweb topology (`"twenty"`)**. Unlike legacy REPLs that required hand-mocked SPV payloads, `kadena-rs` embeds the genuine Chainweb header-braiding simulator right inside `.repl` scripts.

Create a new test script `pact/crosschain-spv.repl` that:

1. Boots a full 20-chain braided Chainweb network (`"twenty"`) with `development` genesis (`coin`, `ns`, `sender00`–`sender09`).
2. Enables strict Chainweb execution rules (`env-chainweb-mode true`)—table gas metering, 150,000 block gas limit, and Chainweb flags.
3. Initiates a cross-chain KDA transfer from **chain 0** to **chain 19** (`coin.transfer-crosschain`), which executes step 0 and yields a target-chain-locked SPV payload.
4. Generates a genuine Merkle `"TXOUT"` SPV proof using `(spv-proof XCHAIN_ID "19")`—automatically mining the exact cross-chain header hops required by the 20-chain Petersen braid!
5. Verifies that redeeming that proof on the **wrong chain** (chain 5) is cryptographically rejected, while redeeming on **chain 19** with `(continue-pact-with-proof 1 PROOF)` succeeds and emits `coin.TRANSFER_XCHAIN_RECD`.

Write `pact/crosschain-spv.repl`:

```pact
;; 1. Boot a full 20-chain braided Chainweb network with development genesis
(env-chains "twenty" true)
(env-chainweb-mode true)

;; 2. Step 0 on chain 0: sender00 sends 25.0 KDA to sender01 on chain 19
(env-chain-data { "chain-id": "0" })
(begin-tx "Initiate cross-chain KDA transfer (chain 0 -> chain 19)")
(defconst XCHAIN_ID (tx-hash))
(env-data
  { "receiver-ks":
    { "keys": ["6be2f485a7af75fedb4b7f153a903f7e6000ca4aa501179c91a2450b777bd2a7"]
    , "pred": "keys-all" } })
(env-sigs
  [ { "key": "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca"
    , "caps":
      [ (coin.GAS)
      , (coin.TRANSFER_XCHAIN "sender00" "sender01" 25.0 "19") ] } ])
(defconst SENDER00_BEFORE (coin.get-balance "sender00"))
(coin.transfer-crosschain "sender00" "sender01" (read-keyset "receiver-ks") "19" 25.0)
(expect "sender00 debited by 25.0 KDA on chain 0"
  (- SENDER00_BEFORE 25.0)
  (coin.get-balance "sender00"))
(commit-tx)

;; 3. Build a genuine Chainweb Merkle SPV proof redeemable on chain 19
;; (automatically seals the intermediate blocks needed across the 20-chain graph)
(defconst PROOF (spv-proof XCHAIN_ID "19"))

;; 4. Negative security check: redeeming on the wrong chain (chain 5) MUST fail
(env-chain-data { "chain-id": "5" })
(begin-tx "Reject SPV proof on wrong target chain")
(env-sigs [])
(expect-failure "wrong target chain rejected" "wrong"
  (continue-pact-with-proof 1 PROOF))
(rollback-tx)

;; 5. Step 1 on chain 19: verify Merkle SPV proof against chain 19's headers and credit sender01
(env-chain-data { "chain-id": "19" })
(begin-tx "Redeem SPV proof on chain 19")
(env-sigs [])
(defconst SENDER01_BEFORE (coin.get-balance "sender01"))
(continue-pact-with-proof 1 PROOF)
(expect-emitted "emits cross-chain received event" "coin.TRANSFER_XCHAIN_RECD"
  ["" "sender01" 25.0 "0"])
(expect "sender01 credited 25.0 KDA on chain 19"
  (+ SENDER01_BEFORE 25.0)
  (coin.get-balance "sender01"))
(commit-tx)

;; 6. Replay check: redeeming the same proof a second time on chain 19 MUST fail
(begin-tx "Reject replayed SPV proof on chain 19")
(env-sigs [])
(expect-failure "cannot replay completed defpact" "completed"
  (continue-pact-with-proof 1 PROOF))
(rollback-tx)
```

Run your new 20-chain SPV test:

```bash
pact test pact/crosschain-spv.repl --gas-report
```

Expected output:

```text
pact/crosschain-spv.repl
  ✓ Initiate cross-chain KDA transfer (chain 0 -> chain 19) (gas ...)
  ✓ Reject SPV proof on wrong target chain (gas ...)
  ✓ Redeem SPV proof on chain 19 (gas ...)
  ✓ Reject replayed SPV proof on chain 19 (gas ...)
```

**What just happened?**

- Chain 0 and chain 19 are **not** direct neighbors in Chainweb's 20-chain graph—headers must traverse multiple hops through the braid before chain 19's block header commits to chain 0's payload output root.
- `(spv-proof XCHAIN_ID "19")` sealed the required intermediate blocks across all 20 chains and produced a real Chainweb `"TXOUT"` Merkle proof.
- `(continue-pact-with-proof 1 PROOF)` verified that proof cryptographically against chain 19's headers, proved wrong-chain and replay attacks fail, and resumed `coin.transfer-crosschain` step 1.

---

## Step 4: Execute & Resume Real Cross-Chain Transfers from the CLI

In production (or against a live local devnet), `pact account transfer` automates the entire cross-chain pipeline—sending step 0, polling for cross-chain confirmations, requesting `/spv`, and submitting step 1 on the target chain.

Let's run a live 20-chain local devnet and transfer KDA from chain `0` to chain `19` right from your terminal:

```bash
# 1. Start a detached 20-chain local devnet
pact devnet start --chains twenty --detach

# 2. Generate a keystore key and fund it on chain 0
pact key new alice-xchain
ALICE_PUB=$(pact key export alice-xchain)
pact account fund "k:${ALICE_PUB}" 50.0 --chain 0 --devnet

# 3. Execute a real cross-chain transfer from chain 0 to chain 19
pact account transfer "k:${ALICE_PUB}" "k:${ALICE_PUB}" 12.5 \
  --chain 0 \
  --to-chain 19 \
  --key alice-xchain \
  --devnet

# 4. Verify balances across chains 0 and 19
pact account balance "k:${ALICE_PUB}" --chains 0,19 --devnet
```

You will see `k:<ALICE_PUB>` hold `12.5` KDA on chain `19` and `~37.5` KDA (minus step 0 gas) on chain `0`.

### Resuming an Interrupted Cross-Chain Transfer (`--resume`)

On public networks like `testnet06` or `mainnet01`, cross-chain confirmation takes several blocks (roughly 1–3 minutes). If your laptop loses Wi-Fi or a node times out after step 0 has already burned KDA on the source chain, `pact account transfer` prints a serialized resume state to `stderr`:

```text
resume with: pact account transfer --resume '{"pactId":"...","sourceChain":"0","targetChain":"19",...}'
```

To complete step 1 without ever re-sending step 0, re-run with `--resume` and the target network:

```bash
pact account transfer \
  --resume '{"pactId":"...","sourceChain":"0","targetChain":"19",...}' \
  --network testnet06
```

On `testnet06` and `mainnet01`, step 1 gas is paid automatically by Chainweb's cross-chain gas station (`kadena-xchain-gas`), so you don't even need pre-existing KDA on the destination chain!

:::warning SPV Proof Retention Window
Chainweb nodes only serve SPV proofs within the network's proof retention window. If a saved resume state has expired past that window, `pact account transfer --resume` detects it and refuses to submit a doomed continuation. Always resume interrupted transfers promptly.
:::

When finished with the local devnet, stop it cleanly:

```bash
pact devnet stop
```

---

## Next Steps

- Dive deeper into cross-chain `defpact` design and custom `(verify-spv ...)` protocols in [Defpacts & Cross-Chain SPV](/pact-guide/defpacts-and-crosschain).
- Explore every multi-chain REPL builtin (`env-chains`, `env-chainweb-mode`, `spv-proof`, `continue-pact-with-proof`, `env-mine`, `env-auto-mine`) in [REPL Extensions Reference](/reference/pact-builtins/repl-extensions).
- Continue to the final tutorial: [Private ZK & Midnight Contracts in Pact 5](/tutorials/private-zk-and-midnight).
