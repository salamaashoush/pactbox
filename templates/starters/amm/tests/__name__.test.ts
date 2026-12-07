import { describe, expect, test } from "{{test_runner_pkg}}";
import { type Capability, type Transaction, compareDecimal, decimal, keyset } from "@pact-toolbox/wasm";

import { coin, {{camel_name}} } from "../src/pact/index.js";

const CHAIN = "0";
const GAS_LIMIT = 15_000;
const LOCAL_GAS_LIMIT = 100_000;

describe("{{name}} (constant-product x*y=k AMM)", () => {
  test("mints demo tokens, seeds liquidity, swaps both directions with slippage checks, and removes liquidity", async ({
    network,
    client,
    accounts,
  }) => {
    const alice = accounts.alice!;
    const bob = accounts.bob!;

    async function sendTx<R>(
      signer: typeof alice,
      tx: Transaction<R>,
      caps: readonly Capability[] = [],
    ) {
      const cmd = tx
        .signer(signer.keysetKey, [coin.cap.GAS(), ...caps])
        .meta({ chainId: CHAIN, sender: signer.account, gasLimit: GAS_LIMIT })
        .build(network);
      const [desc] = await client.send(signer.sign(cmd));
      return client.listen<R>(desc!);
    }

    async function readLocal<R>(tx: Transaction<R>) {
      const cmd = tx
        .meta({ chainId: CHAIN, sender: alice.account, gasLimit: LOCAL_GAS_LIMIT })
        .build(network);
      return client.local(cmd, { preflight: false, signatureVerification: false });
    }

    const aliceGuard = keyset([alice.keysetKey]);
    const bobGuard = keyset([bob.keysetKey]);

    // 1. Mint demo tokens from faucet
    const minted = await sendTx(
      alice,
      {{camel_name}}.faucet(alice.account, aliceGuard, decimal("1000.0")),
    );
    expect(minted).toSucceed();
    expect(minted).toEmit({{camel_name}}.event.FAUCET_MINTED);

    const vaultAcctRes = await readLocal({{camel_name}}.vaultAccount());
    expect(vaultAcctRes).toSucceed();
    const vaultAcct = vaultAcctRes.result.status === "success" ? vaultAcctRes.result.data : "";

    // 2. Seed initial liquidity: 100 KDA + 500 PUSD
    const added = await sendTx(
      alice,
      {{camel_name}}.addLiquidity(alice.account, aliceGuard, decimal("100.0"), decimal("500.0")),
      [
        coin.cap.TRANSFER(alice.account, vaultAcct, decimal("100.0")),
        {{camel_name}}.cap.USER_AUTH(alice.account),
      ],
    );
    expect(added).toSucceed();
    expect(added).toEmit({{camel_name}}.event.LIQUIDITY_ADDED);

    const lpBeforeRes = await readLocal({{camel_name}}.lpBalance(alice.account));
    expect(lpBeforeRes).toSucceed();
    const aliceLp = lpBeforeRes.result.status === "success" ? lpBeforeRes.result.data : "0";
    expect(compareDecimal(aliceLp, "0")).toBe(1);

    // 3. Quote and swap 10 KDA -> PUSD (including slippage failure check)
    const quoteTokRes = await readLocal({{camel_name}}.quoteKdaToToken(decimal("10.0")));
    expect(quoteTokRes).toSucceed();
    const quotedTok = quoteTokRes.result.status === "success" ? quoteTokRes.result.data : "0";
    expect(compareDecimal(quotedTok, "0")).toBe(1);

    const badSwap = await sendTx(
      bob,
      {{camel_name}}.swapKdaForToken(bob.account, bobGuard, decimal("10.0"), decimal("999.0")),
      [coin.cap.TRANSFER(bob.account, vaultAcct, decimal("10.0"))],
    );
    expect(badSwap).toFail(/Slippage exceeded/);

    const swap1 = await sendTx(
      bob,
      {{camel_name}}.swapKdaForToken(bob.account, bobGuard, decimal("10.0"), decimal(quotedTok)),
      [coin.cap.TRANSFER(bob.account, vaultAcct, decimal("10.0"))],
    );
    expect(swap1).toSucceed();
    expect(swap1).toEmit({{camel_name}}.event.SWAPPED);

    const bobTokRes = await readLocal({{camel_name}}.tokenBalance(bob.account));
    expect(bobTokRes).toSucceed();
    if (bobTokRes.result.status === "success") {
      expect(compareDecimal(bobTokRes.result.data, quotedTok)).toBe(0);
    }

    // 4. Swap 20 PUSD -> KDA
    const quoteKdaRes = await readLocal({{camel_name}}.quoteTokenToKda(decimal("20.0")));
    expect(quoteKdaRes).toSucceed();
    const quotedKda = quoteKdaRes.result.status === "success" ? quoteKdaRes.result.data : "0";
    expect(compareDecimal(quotedKda, "0")).toBe(1);

    const swap2 = await sendTx(
      bob,
      {{camel_name}}.swapTokenForKda(bob.account, bobGuard, decimal("20.0"), decimal(quotedKda)),
      [{{camel_name}}.cap.USER_AUTH(bob.account)],
    );
    expect(swap2).toSucceed();
    expect(swap2).toEmit({{camel_name}}.event.SWAPPED);

    // 5. Remove half of Alice's LP shares
    const halfLp = (Number(aliceLp) / 2).toFixed(6);
    const removed = await sendTx(
      alice,
      {{camel_name}}.removeLiquidity(alice.account, decimal(halfLp)),
      [{{camel_name}}.cap.USER_AUTH(alice.account)],
    );
    expect(removed).toSucceed();
    expect(removed).toEmit({{camel_name}}.event.LIQUIDITY_REMOVED);

    const lpAfterRes = await readLocal({{camel_name}}.lpBalance(alice.account));
    expect(lpAfterRes).toSucceed();
    if (lpAfterRes.result.status === "success") {
      expect(compareDecimal(lpAfterRes.result.data, aliceLp)).toBe(-1);
    }
  });
});
