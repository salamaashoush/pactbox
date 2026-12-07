import { decimal, keyset, timeFromNow } from "@pact-toolbox/wasm";
import { describe, expect, test } from "{{test_runner_pkg}}";

import { coin, {{camel_name}} } from "../src/pact/index.js";

const CHAIN = "0";

describe("{{name}} escrow", () => {
  test("buyer opens an escrow and releases KDA to seller in step 1", async ({ accounts, client, network, time }) => {
    const alice = accounts.alice;
    const bob = accounts.bob;
    if (!alice || !bob) throw new Error("Expected alice and bob dev accounts");

    const vaultRead = await client.local(
      {{camel_name}}.vaultAccount().meta({ chainId: CHAIN, sender: alice.account }).build(network),
      { preflight: false, signatureVerification: false },
    );
    expect(vaultRead).toSucceed();
    if (vaultRead.result.status !== "success") throw new Error("Failed to read vault account");
    const vault = vaultRead.result.data;

    const bobBefore = Number((await accounts.balance(bob, CHAIN)) ?? "0");
    const amount = decimal("12.5");
    const deadline = timeFromNow(300, new Date(time.now()));

    const openCmd = alice.sign(
      {{camel_name}}.pact
        .trade(
          alice.account,
          keyset([alice.keysetKey]),
          bob.account,
          keyset([bob.keysetKey]),
          amount,
          "Hardware wallet OTC",
          deadline,
        )
        .signer(alice.keysetKey, [coin.cap.GAS(), coin.cap.TRANSFER(alice.account, vault, amount)])
        .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
        .build(network),
    );
    const [openDesc] = await client.send(openCmd);
    if (!openDesc) throw new Error("Missing open escrow descriptor");
    const openRes = await client.listen<string>(openDesc);
    expect(openRes).toSucceed();
    expect(openRes).toEmit({{camel_name}}.event.ESCROW_OPENED);
    if (openRes.result.status !== "success") throw new Error("Open escrow failed");
    const pactId = openRes.result.data;

    const recordRead = await client.local(
      {{camel_name}}.getEscrow(pactId).meta({ chainId: CHAIN, sender: alice.account, gasLimit: 100_000 }).build(network),
      { preflight: false, signatureVerification: false },
    );
    expect(recordRead).toSucceed();
    if (recordRead.result.status !== "success") throw new Error("Failed to read escrow record");
    expect(recordRead.result.data.status).toBe("open");
    expect(Number(recordRead.result.data.amount)).toBe(12.5);

    const releaseCmd = alice.sign(
      {{camel_name}}.pact.trade
        .continue(pactId, 1)
        .signer(alice.keysetKey, [coin.cap.GAS(), {{camel_name}}.cap.BUYER_AUTH(pactId)])
        .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
        .build(network),
    );
    const [releaseDesc] = await client.send(releaseCmd);
    if (!releaseDesc) throw new Error("Missing release descriptor");
    const releaseRes = await client.listen(releaseDesc);
    expect(releaseRes).toSucceed();
    expect(releaseRes).toEmit({{camel_name}}.event.ESCROW_RELEASED);

    const bobAfter = Number((await accounts.balance(bob, CHAIN)) ?? "0");
    expect(bobAfter - bobBefore).toBeCloseTo(12.5, 6);

    const closedRead = await client.local(
      {{camel_name}}.getEscrow(pactId).meta({ chainId: CHAIN, sender: alice.account, gasLimit: 100_000 }).build(network),
      { preflight: false, signatureVerification: false },
    );
    expect(closedRead).toSucceed();
    if (closedRead.result.status !== "success") throw new Error("Failed to read released escrow");
    expect(closedRead.result.data.status).toBe("released");
  });

  test("buyer cannot refund before deadline, and rolls back to refund after deadline", async ({
    accounts,
    client,
    network,
    time,
  }) => {
    const alice = accounts.alice;
    const bob = accounts.bob;
    if (!alice || !bob) throw new Error("Expected alice and bob dev accounts");

    const vaultRead = await client.local(
      {{camel_name}}.vaultAccount().meta({ chainId: CHAIN, sender: alice.account }).build(network),
      { preflight: false, signatureVerification: false },
    );
    if (vaultRead.result.status !== "success") throw new Error("Failed to read vault account");
    const vault = vaultRead.result.data;

    const amount = decimal("8.0");
    const deadline = timeFromNow(60, new Date(time.now()));

    const openCmd = alice.sign(
      {{camel_name}}.pact
        .trade(
          alice.account,
          keyset([alice.keysetKey]),
          bob.account,
          keyset([bob.keysetKey]),
          amount,
          "Milestone delivery",
          deadline,
        )
        .signer(alice.keysetKey, [coin.cap.GAS(), coin.cap.TRANSFER(alice.account, vault, amount)])
        .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
        .build(network),
    );
    const [openDesc] = await client.send(openCmd);
    if (!openDesc) throw new Error("Missing open descriptor");
    const openRes = await client.listen<string>(openDesc);
    expect(openRes).toSucceed();
    if (openRes.result.status !== "success") throw new Error("Open escrow failed");
    const pactId = openRes.result.data;

    const aliceAfterOpen = Number((await accounts.balance(alice, CHAIN)) ?? "0");

    const earlyCmd = alice.sign(
      {{camel_name}}.pact.trade
        .rollback(pactId, 0)
        .signer(alice.keysetKey, [coin.cap.GAS(), {{camel_name}}.cap.BUYER_AUTH(pactId)])
        .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
        .build(network),
    );
    const [earlyDesc] = await client.send(earlyCmd);
    if (!earlyDesc) throw new Error("Missing early rollback descriptor");
    const earlyRes = await client.listen(earlyDesc);
    expect(earlyRes).toFail("Cannot refund before deadline");

    await time.advance(120);

    const refundCmd = alice.sign(
      {{camel_name}}.pact.trade
        .rollback(pactId, 0)
        .signer(alice.keysetKey, [coin.cap.GAS(), {{camel_name}}.cap.BUYER_AUTH(pactId)])
        .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
        .build(network),
    );
    const [refundDesc] = await client.send(refundCmd);
    if (!refundDesc) throw new Error("Missing refund descriptor");
    const refundRes = await client.listen(refundDesc);
    expect(refundRes).toSucceed();
    expect(refundRes).toEmit({{camel_name}}.event.ESCROW_REFUNDED);

    const aliceAfterRefund = Number((await accounts.balance(alice, CHAIN)) ?? "0");
    expect(aliceAfterRefund - aliceAfterOpen).toBeGreaterThan(7.9);

    const refundedRead = await client.local(
      {{camel_name}}.getEscrow(pactId).meta({ chainId: CHAIN, sender: alice.account, gasLimit: 100_000 }).build(network),
      { preflight: false, signatureVerification: false },
    );
    expect(refundedRead).toSucceed();
    if (refundedRead.result.status !== "success") throw new Error("Failed to read refunded escrow");
    expect(refundedRead.result.data.status).toBe("refunded");
  });
});
