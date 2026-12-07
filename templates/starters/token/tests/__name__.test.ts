/// <reference types="{{test_runner_pkg}}/client" />
import { expect, test } from "{{test_runner_pkg}}";
import type { TestAccount, TestFixtures } from "@pact-toolbox/test";
import { type Capability, type Transaction, compareDecimal, decimal, keyset } from "@pact-toolbox/wasm";

import { coin, {{camel_name}} } from "../src/pact/index.js";

const SOURCE_CHAIN = "0";
const TARGET_CHAIN = "1";

function accountOf(accounts: TestFixtures["accounts"], name: string): TestAccount {
  const found = accounts[name];
  if (found === undefined) throw new Error(`Missing test account "${name}" in pact.toml`);
  return found;
}

async function sendTx<R>(
  ctx: Pick<TestFixtures, "client" | "network">,
  signer: TestAccount,
  chainId: string,
  tx: Transaction<R>,
  caps: readonly Capability[],
) {
  const command = tx
    .signer(signer.keysetKey, [coin.cap.GAS(), ...caps])
    .meta({ chainId, sender: signer.account })
    .build(ctx.network);
  const [descriptor] = await ctx.client.send(signer.sign(command));
  if (descriptor === undefined) throw new Error("Node did not return a request key");
  const result = await ctx.client.listen<R>(descriptor);
  return { descriptor, result };
}

async function readBalance(
  ctx: Pick<TestFixtures, "client" | "network">,
  chainId: string,
  account: string,
) {
  const command = {{camel_name}}
    .getBalance(account)
    .meta({ chainId, sender: account })
    .build(ctx.network);
  return ctx.client.local(command, { preflight: false, signatureVerification: false });
}

async function readSupply(
  ctx: Pick<TestFixtures, "client" | "network">,
  chainId: string,
  sender: string,
) {
  const command = {{camel_name}}
    .totalSupply()
    .meta({ chainId, sender })
    .build(ctx.network);
  return ctx.client.local(command, { preflight: false, signatureVerification: false });
}

test("deployer mints tokens and updates total supply", async ({ accounts, client, network }) => {
  const alice = accountOf(accounts, "alice");
  const amount = decimal("1000.0");

  const { result: minted } = await sendTx(
    { client, network },
    alice,
    SOURCE_CHAIN,
    {{camel_name}}.mint(alice.account, keyset([alice.keysetKey]), amount),
    [{{camel_name}}.cap.MINTER()],
  );

  expect(minted).toSucceed();
  expect(minted).toEmit({{camel_name}}.event.MINT, [alice.account, amount]);

  const bal = await readBalance({ client, network }, SOURCE_CHAIN, alice.account);
  expect(bal).toSucceed();
  if (bal.result.status === "success") {
    expect(compareDecimal(bal.result.data, "1000.0")).toBe(0);
  }

  const supply = await readSupply({ client, network }, SOURCE_CHAIN, alice.account);
  expect(supply).toSucceed();
  if (supply.result.status === "success") {
    expect(compareDecimal(supply.result.data, "1000.0")).toBe(0);
  }
});

test("transfers tokens with transfer-create and burns supply", async ({ accounts, client, network }) => {
  const alice = accountOf(accounts, "alice");
  const bob = accountOf(accounts, "bob");

  const { result: minted } = await sendTx(
    { client, network },
    alice,
    SOURCE_CHAIN,
    {{camel_name}}.mint(alice.account, keyset([alice.keysetKey]), decimal("500.0")),
    [{{camel_name}}.cap.MINTER()],
  );
  expect(minted).toSucceed();

  const xferAmount = decimal("175.5");
  const { result: transferred } = await sendTx(
    { client, network },
    alice,
    SOURCE_CHAIN,
    {{camel_name}}.transferCreate(alice.account, bob.account, keyset([bob.keysetKey]), xferAmount),
    [{{camel_name}}.cap.TRANSFER(alice.account, bob.account, xferAmount)],
  );
  expect(transferred).toSucceed();
  expect(transferred).toEmit({{camel_name}}.event.TRANSFER, [alice.account, bob.account, xferAmount]);

  const bobBal = await readBalance({ client, network }, SOURCE_CHAIN, bob.account);
  expect(bobBal).toSucceed();
  if (bobBal.result.status === "success") {
    expect(compareDecimal(bobBal.result.data, "175.5")).toBe(0);
  }

  const burnAmount = decimal("24.5");
  const { result: burned } = await sendTx(
    { client, network },
    alice,
    SOURCE_CHAIN,
    {{camel_name}}.burn(alice.account, burnAmount),
    [{{camel_name}}.cap.BURN(alice.account, burnAmount)],
  );
  expect(burned).toSucceed();
  expect(burned).toEmit({{camel_name}}.event.BURN, [alice.account, burnAmount]);

  const aliceBal = await readBalance({ client, network }, SOURCE_CHAIN, alice.account);
  expect(aliceBal).toSucceed();
  if (aliceBal.result.status === "success") {
    expect(compareDecimal(aliceBal.result.data, "300.0")).toBe(0);
  }

  const supply = await readSupply({ client, network }, SOURCE_CHAIN, alice.account);
  expect(supply).toSucceed();
  if (supply.result.status === "success") {
    expect(compareDecimal(supply.result.data, "475.5")).toBe(0);
  }
});

test("rejects minting from an unauthorized account", async ({ accounts, client, network }) => {
  const bob = accountOf(accounts, "bob");

  const { result: denied } = await sendTx(
    { client, network },
    bob,
    SOURCE_CHAIN,
    {{camel_name}}.mint(bob.account, keyset([bob.keysetKey]), decimal("100.0")),
    [{{camel_name}}.cap.MINTER()],
  );

  expect(denied).toFail("Keyset failure");
});

test("completes a cross-chain transfer from chain 0 to chain 1 via SPV proof", async ({
  accounts,
  client,
  network,
}) => {
  const alice = accountOf(accounts, "alice");
  const bob = accountOf(accounts, "bob");

  const { result: minted } = await sendTx(
    { client, network },
    alice,
    SOURCE_CHAIN,
    {{camel_name}}.mint(alice.account, keyset([alice.keysetKey]), decimal("400.0")),
    [{{camel_name}}.cap.MINTER()],
  );
  expect(minted).toSucceed();

  const xchainAmount = decimal("150.0");
  const { descriptor: startDesc, result: step0 } = await sendTx(
    { client, network },
    alice,
    SOURCE_CHAIN,
    {{camel_name}}.pact.transferCrosschain(
      alice.account,
      bob.account,
      keyset([bob.keysetKey]),
      TARGET_CHAIN,
      xchainAmount,
    ),
    [{{camel_name}}.cap.TRANSFER_XCHAIN(alice.account, bob.account, xchainAmount, TARGET_CHAIN)],
  );
  expect(step0).toSucceed();

  if (client.waitForSpv === undefined) {
    throw new Error("Test client does not support waitForSpv");
  }
  const proof = await client.waitForSpv(startDesc, TARGET_CHAIN);
  const pactId = startDesc.requestKey;

  const { result: step1 } = await sendTx(
    { client, network },
    bob,
    TARGET_CHAIN,
    {{camel_name}}.pact.transferCrosschain.continue(pactId, 1, { proof }),
    [],
  );
  expect(step1).toSucceed();
  expect(step1).toEmit({{camel_name}}.event.TRANSFER_XCHAIN_RECD, ["", bob.account, xchainAmount, SOURCE_CHAIN]);

  const aliceChain0 = await readBalance({ client, network }, SOURCE_CHAIN, alice.account);
  expect(aliceChain0).toSucceed();
  if (aliceChain0.result.status === "success") {
    expect(compareDecimal(aliceChain0.result.data, "250.0")).toBe(0);
  }

  const bobChain1 = await readBalance({ client, network }, TARGET_CHAIN, bob.account);
  expect(bobChain1).toSucceed();
  if (bobChain1.result.status === "success") {
    expect(compareDecimal(bobChain1.result.data, "150.0")).toBe(0);
  }

  const supplyChain1 = await readSupply({ client, network }, TARGET_CHAIN, bob.account);
  expect(supplyChain1).toSucceed();
  if (supplyChain1.result.status === "success") {
    expect(compareDecimal(supplyChain1.result.data, "150.0")).toBe(0);
  }
});
