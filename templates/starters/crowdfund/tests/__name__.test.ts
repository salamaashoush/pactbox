import { decimal, keyset, timeFromNow } from "@pact-toolbox/wasm";
import { describe, expect, test } from "{{test_runner_pkg}}";

import { coin, {{camel_name}} } from "../src/pact/index.js";

const CHAIN = "0";

describe("{{name}} crowdfund", () => {
  test("creator launches a campaign, backers fund the goal, and creator claims KDA", async ({
    accounts,
    client,
    network,
    time,
  }) => {
    const alice = accounts.alice;
    const bob = accounts.bob;
    if (!alice || !bob) throw new Error("Expected alice and bob dev accounts");
    const carol = await accounts.create("carol", { chain: CHAIN, fund: "50.0" });

    const vaultRead = await client.local(
      {{camel_name}}.vaultAccount().meta({ chainId: CHAIN, sender: alice.account }).build(network),
      { preflight: false, signatureVerification: false },
    );
    expect(vaultRead).toSucceed();
    if (vaultRead.result.status !== "success") throw new Error("Failed to read vault account");
    const vault = vaultRead.result.data;

    const campaignId = "open-node-kit";
    const deadline = timeFromNow(300, new Date(time.now()));

    const createCmd = alice.sign(
      {{camel_name}}
        .createCampaign(
          campaignId,
          "Open-Source Node Kit",
          "Community hardware for local Chainweb nodes.",
          alice.account,
          keyset([alice.keysetKey]),
          decimal("25.0"),
          deadline,
        )
        .signer(alice.keysetKey, [coin.cap.GAS(), {{camel_name}}.cap.CREATOR_AUTH(campaignId)])
        .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
        .build(network),
    );
    const [createDesc] = await client.send(createCmd);
    if (!createDesc) throw new Error("Missing createCampaign descriptor");
    const createRes = await client.listen<string>(createDesc);
    expect(createRes).toSucceed();
    expect(createRes).toEmit({{camel_name}}.event.CAMPAIGN_CREATED);

    const bobAmount = decimal("15.0");
    const bobPledgeCmd = bob.sign(
      {{camel_name}}
        .pledge(campaignId, bob.account, keyset([bob.keysetKey]), bobAmount)
        .signer(bob.keysetKey, [coin.cap.GAS(), coin.cap.TRANSFER(bob.account, vault, bobAmount)])
        .meta({ chainId: CHAIN, sender: bob.account, gasLimit: 10_000 })
        .build(network),
    );
    const [bobDesc] = await client.send(bobPledgeCmd);
    if (!bobDesc) throw new Error("Missing Bob pledge descriptor");
    const bobRes = await client.listen(bobDesc);
    expect(bobRes).toSucceed();
    expect(bobRes).toEmit({{camel_name}}.event.PLEDGED);

    const carolAmount = decimal("12.0");
    const carolPledgeCmd = carol.sign(
      {{camel_name}}
        .pledge(campaignId, carol.account, keyset([carol.keysetKey]), carolAmount)
        .signer(carol.keysetKey, [coin.cap.GAS(), coin.cap.TRANSFER(carol.account, vault, carolAmount)])
        .meta({ chainId: CHAIN, sender: carol.account, gasLimit: 10_000 })
        .build(network),
    );
    const [carolDesc] = await client.send(carolPledgeCmd);
    if (!carolDesc) throw new Error("Missing Carol pledge descriptor");
    const carolRes = await client.listen(carolDesc);
    expect(carolRes).toSucceed();

    const campaignRead = await client.local(
      {{camel_name}}.getCampaign(campaignId).meta({ chainId: CHAIN, sender: alice.account, gasLimit: 100_000 }).build(network),
      { preflight: false, signatureVerification: false },
    );
    expect(campaignRead).toSucceed();
    if (campaignRead.result.status !== "success") throw new Error("Failed to read campaign");
    expect(Number(campaignRead.result.data.raised)).toBeCloseTo(27, 6);
    expect(campaignRead.result.data["backer-count"]).toBe(2n);
    expect(campaignRead.result.data.claimed).toBe(false);

    const aliceBeforeClaim = Number((await accounts.balance(alice, CHAIN)) ?? "0");
    const claimCmd = alice.sign(
      {{camel_name}}
        .claim(campaignId)
        .signer(alice.keysetKey, [coin.cap.GAS(), {{camel_name}}.cap.CREATOR_AUTH(campaignId)])
        .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
        .build(network),
    );
    const [claimDesc] = await client.send(claimCmd);
    if (!claimDesc) throw new Error("Missing claim descriptor");
    const claimRes = await client.listen(claimDesc);
    expect(claimRes).toSucceed();
    expect(claimRes).toEmit({{camel_name}}.event.CLAIMED);

    const aliceAfterClaim = Number((await accounts.balance(alice, CHAIN)) ?? "0");
    expect(aliceAfterClaim - aliceBeforeClaim).toBeGreaterThan(26.9);

    const claimedRead = await client.local(
      {{camel_name}}.getCampaign(campaignId).meta({ chainId: CHAIN, sender: alice.account, gasLimit: 100_000 }).build(network),
      { preflight: false, signatureVerification: false },
    );
    expect(claimedRead).toSucceed();
    if (claimedRead.result.status !== "success") throw new Error("Failed to read claimed campaign");
    expect(claimedRead.result.data.claimed).toBe(true);
  });

  test("backers reclaim full refunds after deadline when campaign misses its goal", async ({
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

    const campaignId = "lunar-relay";
    const deadline = timeFromNow(60, new Date(time.now()));

    const createCmd = alice.sign(
      {{camel_name}}
        .createCampaign(
          campaignId,
          "Lunar Relay",
          "Ambitious off-world relay.",
          alice.account,
          keyset([alice.keysetKey]),
          decimal("100.0"),
          deadline,
        )
        .signer(alice.keysetKey, [coin.cap.GAS(), {{camel_name}}.cap.CREATOR_AUTH(campaignId)])
        .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
        .build(network),
    );
    const [createDesc] = await client.send(createCmd);
    if (!createDesc) throw new Error("Missing createCampaign descriptor");
    expect(await client.listen(createDesc)).toSucceed();

    const pledgeAmt = decimal("10.0");
    const pledgeCmd = bob.sign(
      {{camel_name}}
        .pledge(campaignId, bob.account, keyset([bob.keysetKey]), pledgeAmt)
        .signer(bob.keysetKey, [coin.cap.GAS(), coin.cap.TRANSFER(bob.account, vault, pledgeAmt)])
        .meta({ chainId: CHAIN, sender: bob.account, gasLimit: 10_000 })
        .build(network),
    );
    const [pledgeDesc] = await client.send(pledgeCmd);
    if (!pledgeDesc) throw new Error("Missing pledge descriptor");
    expect(await client.listen(pledgeDesc)).toSucceed();

    const bobAfterPledge = Number((await accounts.balance(bob, CHAIN)) ?? "0");

    const earlyRefundCmd = bob.sign(
      {{camel_name}}
        .refund(campaignId, bob.account)
        .signer(bob.keysetKey, [coin.cap.GAS(), {{camel_name}}.cap.BACKER_AUTH(campaignId, bob.account)])
        .meta({ chainId: CHAIN, sender: bob.account, gasLimit: 10_000 })
        .build(network),
    );
    const [earlyDesc] = await client.send(earlyRefundCmd);
    if (!earlyDesc) throw new Error("Missing early refund descriptor");
    expect(await client.listen(earlyDesc)).toFail("Campaign is still active");

    await time.advance(120);

    const refundCmd = bob.sign(
      {{camel_name}}
        .refund(campaignId, bob.account)
        .signer(bob.keysetKey, [coin.cap.GAS(), {{camel_name}}.cap.BACKER_AUTH(campaignId, bob.account)])
        .meta({ chainId: CHAIN, sender: bob.account, gasLimit: 10_000 })
        .build(network),
    );
    const [refundDesc] = await client.send(refundCmd);
    if (!refundDesc) throw new Error("Missing refund descriptor");
    const refundRes = await client.listen(refundDesc);
    expect(refundRes).toSucceed();
    expect(refundRes).toEmit({{camel_name}}.event.REFUNDED);

    const bobAfterRefund = Number((await accounts.balance(bob, CHAIN)) ?? "0");
    expect(bobAfterRefund - bobAfterPledge).toBeGreaterThan(9.9);

    const pledgeRead = await client.local(
      {{camel_name}}
        .getPledge(campaignId, bob.account)
        .meta({ chainId: CHAIN, sender: bob.account, gasLimit: 100_000 })
        .build(network),
      { preflight: false, signatureVerification: false },
    );
    expect(pledgeRead).toSucceed();
    if (pledgeRead.result.status !== "success") throw new Error("Failed to read pledge");
    expect(pledgeRead.result.data.refunded).toBe(true);
  });
});
