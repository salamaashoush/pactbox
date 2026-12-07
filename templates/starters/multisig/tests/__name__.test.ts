import { describe, expect, test } from "{{test_runner_pkg}}";
import { type Capability, type Transaction, compareDecimal, decimal, keyset } from "@pact-toolbox/wasm";

import { coin, {{camel_name}} } from "../src/pact/index.js";

const CHAIN = "0";
const GAS_LIMIT = 15_000;
const LOCAL_GAS_LIMIT = 100_000;

describe("{{name}} (M-of-N DAO treasury)", () => {
  test("creates a 2-of-3 vault, deposits KDA, enforces threshold, revokes/approves, and executes payout", async ({
    network,
    client,
    accounts,
  }) => {
    const alice = accounts.alice!;
    const bob = accounts.bob!;
    const carol = accounts.carol!;
    const recipient = await accounts.create("recipient", { fund: "10.0" });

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

    const vaultId = "dao-treasury";
    const owners = [alice.account, bob.account, carol.account];
    const guards = [
      keyset([alice.keysetKey]),
      keyset([bob.keysetKey]),
      keyset([carol.keysetKey]),
    ];

    const created = await sendTx(
      alice,
      {{camel_name}}.createVault(vaultId, "Core DAO Treasury", owners, guards, 2n),
    );
    expect(created).toSucceed();
    expect(created).toEmit({{camel_name}}.event.VAULT_CREATED);

    const vaultAcctRes = await readLocal({{camel_name}}.vaultAccount(vaultId));
    expect(vaultAcctRes).toSucceed();
    const vaultAcct = vaultAcctRes.result.status === "success" ? vaultAcctRes.result.data : "";

    const deposited = await sendTx(
      alice,
      {{camel_name}}.deposit(vaultId, alice.account, decimal("50.0")),
      [coin.cap.TRANSFER(alice.account, vaultAcct, decimal("50.0"))],
    );
    expect(deposited).toSucceed();
    expect(deposited).toEmit({{camel_name}}.event.DEPOSITED);

    const balAfterDeposit = await readLocal({{camel_name}}.vaultBalance(vaultId));
    expect(balAfterDeposit).toSucceed();
    if (balAfterDeposit.result.status === "success") {
      expect(compareDecimal(balAfterDeposit.result.data, "50.0")).toBe(0);
    }

    const proposalId = "grant-1";
    const proposed = await sendTx(
      alice,
      {{camel_name}}.propose(
        vaultId,
        proposalId,
        alice.account,
        recipient.account,
        keyset([recipient.keysetKey]),
        decimal("15.0"),
        "Ecosystem builder grant",
      ),
      [{{camel_name}}.cap.OWNER_AUTH(vaultId, alice.account)],
    );
    expect(proposed).toSucceed();
    expect(proposed).toEmit({{camel_name}}.event.PROPOSED);

    // 1 of 2 approvals is not enough to execute
    const premature = await sendTx(
      alice,
      {{camel_name}}.execute(proposalId, alice.account),
      [{{camel_name}}.cap.OWNER_AUTH(vaultId, alice.account)],
    );
    expect(premature).toFail(/Insufficient approvals/);

    // Bob approves -> 2/2, revokes -> 1/2, re-approves -> 2/2
    const approved = await sendTx(
      bob,
      {{camel_name}}.approve(proposalId, bob.account),
      [{{camel_name}}.cap.OWNER_AUTH(vaultId, bob.account)],
    );
    expect(approved).toSucceed();
    expect(approved).toEmit({{camel_name}}.event.APPROVED);

    const revoked = await sendTx(
      bob,
      {{camel_name}}.revoke(proposalId, bob.account),
      [{{camel_name}}.cap.OWNER_AUTH(vaultId, bob.account)],
    );
    expect(revoked).toSucceed();
    expect(revoked).toEmit({{camel_name}}.event.REVOKED);

    const reApproved = await sendTx(
      bob,
      {{camel_name}}.approve(proposalId, bob.account),
      [{{camel_name}}.cap.OWNER_AUTH(vaultId, bob.account)],
    );
    expect(reApproved).toSucceed();

    const recipientBefore = (await accounts.balance(recipient)) ?? "0";
    const executed = await sendTx(
      bob,
      {{camel_name}}.execute(proposalId, bob.account),
      [{{camel_name}}.cap.OWNER_AUTH(vaultId, bob.account)],
    );
    expect(executed).toSucceed();
    expect(executed).toEmit({{camel_name}}.event.EXECUTED);

    const recipientAfter = (await accounts.balance(recipient)) ?? "0";
    expect(compareDecimal(recipientAfter, recipientBefore)).toBe(1);
    expect(compareDecimal(recipientAfter, "25.0")).toBe(0);

    const balAfterExecute = await readLocal({{camel_name}}.vaultBalance(vaultId));
    expect(balAfterExecute).toSucceed();
    if (balAfterExecute.result.status === "success") {
      expect(compareDecimal(balAfterExecute.result.data, "35.0")).toBe(0);
    }

    // Re-executing an executed proposal is rejected
    const doubleExec = await sendTx(
      bob,
      {{camel_name}}.execute(proposalId, bob.account),
      [{{camel_name}}.cap.OWNER_AUTH(vaultId, bob.account)],
    );
    expect(doubleExec).toFail(/already executed/i);
  });
});
