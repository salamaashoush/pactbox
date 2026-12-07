/// <reference types="{{test_runner_pkg}}/client" />
import { expect, test } from "{{test_runner_pkg}}";
import type { TestAccount, TestFixtures } from "@pact-toolbox/test";
import { type Capability, type Transaction, compareDecimal, decimal, keyset } from "@pact-toolbox/wasm";

import { coin, collectionPolicyV1, ledger, {{camel_name}} } from "../src/pact/index.js";

const CHAIN = "0";
const GAS_LIMIT = 100_000;

function accountOf(accounts: TestFixtures["accounts"], name: string): TestAccount {
  const found = accounts[name];
  if (found === undefined) throw new Error(`Missing test account "${name}" in pact.toml`);
  return found;
}

async function localRead<R>(
  ctx: Pick<TestFixtures, "client" | "network">,
  sender: string,
  tx: Transaction<R>,
): Promise<R> {
  const command = tx.meta({ chainId: CHAIN, sender, gasLimit: GAS_LIMIT }).build(ctx.network);
  const res = await ctx.client.local(command, { preflight: false, signatureVerification: false });
  expect(res).toSucceed();
  if (res.result.status !== "success") {
    throw new Error(res.result.error.message);
  }
  return res.result.data;
}

async function runTx<R>(
  ctx: Pick<TestFixtures, "client" | "network">,
  signer: TestAccount,
  tx: Transaction<R>,
  caps: readonly Capability[],
) {
  const command = tx
    .signer(signer.keysetKey, [coin.cap.GAS(), ...caps])
    .meta({ chainId: CHAIN, sender: signer.account, gasLimit: GAS_LIMIT })
    .build(ctx.network);
  const [descriptor] = await ctx.client.send(signer.sign(command));
  if (descriptor === undefined) throw new Error("Node did not return a request key");
  return ctx.client.listen<R>(descriptor);
}

test("creates a Marmalade v2 collection and mints a 1-of-1 NFT", async ({ accounts, client, network }) => {
  const ctx = { client, network };
  const alice = accountOf(accounts, "alice");
  const aliceGuard = keyset([alice.keysetKey]);

  const collectionId = await localRead(
    ctx,
    alice.account,
    {{camel_name}}.previewCollectionId("Genesis Orbs", aliceGuard),
  );

  const created = await runTx(
    ctx,
    alice,
    {{camel_name}}.createCollection("Genesis Orbs", 5n, alice.account, aliceGuard),
    [collectionPolicyV1.cap.COLLECTION(collectionId, "Genesis Orbs", 5n, aliceGuard)],
  );
  expect(created).toSucceed();
  expect(created).toEmit({{camel_name}}.event.COLLECTION_CREATED, [
    collectionId,
    "Genesis Orbs",
    5n,
    alice.account,
  ]);

  const marmaladeCollection = await localRead(
    ctx,
    alice.account,
    collectionPolicyV1.getCollection(collectionId),
  );
  expect(marmaladeCollection.name).toBe("Genesis Orbs");
  expect(marmaladeCollection["max-size"]).toBe(5n);

  const uri = "ipfs://genesis-orb-1";
  const tokenId = await localRead(ctx, alice.account, {{camel_name}}.previewTokenId(uri, aliceGuard));
  const royalty = decimal("0.05");

  const minted = await runTx(
    ctx,
    alice,
    {{camel_name}}
      .mintNft(collectionId, "Orb #1", uri, alice.account, aliceGuard, royalty)
      .data("collection_id", collectionId),
    [
      collectionPolicyV1.cap.TOKEN_COLLECTION(collectionId, tokenId),
      ledger.cap.CREATE_TOKEN(tokenId, aliceGuard),
      ledger.cap.MINT(tokenId, alice.account, decimal("1.0")),
    ],
  );
  expect(minted).toSucceed();
  expect(minted).toEmit({{camel_name}}.event.NFT_MINTED, [
    tokenId,
    collectionId,
    "Orb #1",
    alice.account,
    royalty,
  ]);

  const balance = await localRead(ctx, alice.account, ledger.getBalance(tokenId, alice.account));
  expect(compareDecimal(balance, "1")).toBe(0);

  const indexed = await localRead(ctx, alice.account, {{camel_name}}.getNft(tokenId));
  expect(indexed.owner).toBe(alice.account);
  expect(indexed.name).toBe("Orb #1");
  expect(indexed.listed).toBe(false);
});

test("lists an NFT in escrow, sells it for KDA, and pays creator royalty on resale", async ({
  accounts,
  client,
  network,
}) => {
  const ctx = { client, network };
  const alice = accountOf(accounts, "alice");
  const bob = accountOf(accounts, "bob");
  const carol = await accounts.create("carol", { chain: CHAIN, fund: "100.0" });

  const aliceGuard = keyset([alice.keysetKey]);
  const bobGuard = keyset([bob.keysetKey]);
  const carolGuard = keyset([carol.keysetKey]);

  const collectionId = await localRead(
    ctx,
    alice.account,
    {{camel_name}}.previewCollectionId("Prism Series", aliceGuard),
  );
  const created = await runTx(
    ctx,
    alice,
    {{camel_name}}.createCollection("Prism Series", 10n, alice.account, aliceGuard),
    [collectionPolicyV1.cap.COLLECTION(collectionId, "Prism Series", 10n, aliceGuard)],
  );
  expect(created).toSucceed();

  const uri = "ipfs://prism-1";
  const tokenId = await localRead(ctx, alice.account, {{camel_name}}.previewTokenId(uri, aliceGuard));
  const minted = await runTx(
    ctx,
    alice,
    {{camel_name}}
      .mintNft(collectionId, "Prism #1", uri, alice.account, aliceGuard, decimal("0.1"))
      .data("collection_id", collectionId),
    [
      collectionPolicyV1.cap.TOKEN_COLLECTION(collectionId, tokenId),
      ledger.cap.CREATE_TOKEN(tokenId, aliceGuard),
      ledger.cap.MINT(tokenId, alice.account, decimal("1.0")),
    ],
  );
  expect(minted).toSucceed();

  const escrow = await localRead(ctx, alice.account, {{camel_name}}.escrowAccount(tokenId));

  // Alice lists Prism #1 for 10 KDA
  const listed = await runTx(
    ctx,
    alice,
    {{camel_name}}.listNft(tokenId, alice.account, decimal("10.0")),
    [ledger.cap.TRANSFER(tokenId, alice.account, escrow, decimal("1.0"))],
  );
  expect(listed).toSucceed();
  expect(listed).toEmit({{camel_name}}.event.NFT_LISTED, [tokenId, alice.account, decimal("10.0")]);

  const escrowBalance = await localRead(ctx, alice.account, ledger.getBalance(tokenId, escrow));
  expect(compareDecimal(escrowBalance, "1")).toBe(0);

  // Bob buys Prism #1 from Alice (primary sale)
  const primaryQuote = await localRead(ctx, bob.account, {{camel_name}}.quoteBuy(tokenId, bob.account));
  expect(compareDecimal(primaryQuote.royalty, "0")).toBe(0);
  expect(compareDecimal(primaryQuote["seller-payout"], "10")).toBe(0);

  const primaryBuy = await runTx(
    ctx,
    bob,
    {{camel_name}}.buyNft(tokenId, bob.account, bobGuard),
    [coin.cap.TRANSFER(bob.account, primaryQuote.seller, primaryQuote["seller-payout"])],
  );
  expect(primaryBuy).toSucceed();

  const bobBalance = await localRead(ctx, bob.account, ledger.getBalance(tokenId, bob.account));
  expect(compareDecimal(bobBalance, "1")).toBe(0);

  // Bob lists Prism #1 for 20 KDA, Carol buys it -> Alice earns 10% (2 KDA) creator royalty
  const relisted = await runTx(
    ctx,
    bob,
    {{camel_name}}.listNft(tokenId, bob.account, decimal("20.0")),
    [ledger.cap.TRANSFER(tokenId, bob.account, escrow, decimal("1.0"))],
  );
  expect(relisted).toSucceed();

  const aliceBefore = await localRead(ctx, alice.account, coin.getBalance(alice.account));
  const resaleQuote = await localRead(ctx, carol.account, {{camel_name}}.quoteBuy(tokenId, carol.account));
  expect(compareDecimal(resaleQuote.royalty, "2")).toBe(0);
  expect(compareDecimal(resaleQuote["seller-payout"], "18")).toBe(0);

  const resaleBuy = await runTx(
    ctx,
    carol,
    {{camel_name}}.buyNft(tokenId, carol.account, carolGuard),
    [
      coin.cap.TRANSFER(carol.account, resaleQuote.creator, resaleQuote.royalty),
      coin.cap.TRANSFER(carol.account, resaleQuote.seller, resaleQuote["seller-payout"]),
    ],
  );
  expect(resaleBuy).toSucceed();
  expect(resaleBuy).toEmit({{camel_name}}.event.NFT_SOLD, [
    tokenId,
    bob.account,
    carol.account,
    decimal("20.0"),
    decimal("2.0"),
  ]);

  const carolNftBalance = await localRead(ctx, carol.account, ledger.getBalance(tokenId, carol.account));
  expect(compareDecimal(carolNftBalance, "1")).toBe(0);

  const aliceAfter = await localRead(ctx, alice.account, coin.getBalance(alice.account));
  expect(Number(aliceAfter) - Number(aliceBefore)).toBeCloseTo(2, 6);
});

test("cancels a listing and transfers an NFT directly on marmalade-v2.ledger", async ({
  accounts,
  client,
  network,
}) => {
  const ctx = { client, network };
  const alice = accountOf(accounts, "alice");
  const bob = accountOf(accounts, "bob");
  const aliceGuard = keyset([alice.keysetKey]);
  const bobGuard = keyset([bob.keysetKey]);

  const collectionId = await localRead(
    ctx,
    alice.account,
    {{camel_name}}.previewCollectionId("Direct Transfer", aliceGuard),
  );
  expect(
    await runTx(
      ctx,
      alice,
      {{camel_name}}.createCollection("Direct Transfer", 0n, alice.account, aliceGuard),
      [collectionPolicyV1.cap.COLLECTION(collectionId, "Direct Transfer", 0n, aliceGuard)],
    ),
  ).toSucceed();

  const uri = "ipfs://direct-1";
  const tokenId = await localRead(ctx, alice.account, {{camel_name}}.previewTokenId(uri, aliceGuard));
  expect(
    await runTx(
      ctx,
      alice,
      {{camel_name}}
        .mintNft(collectionId, "Direct #1", uri, alice.account, aliceGuard, decimal("0.0"))
        .data("collection_id", collectionId),
      [
        collectionPolicyV1.cap.TOKEN_COLLECTION(collectionId, tokenId),
        ledger.cap.CREATE_TOKEN(tokenId, aliceGuard),
        ledger.cap.MINT(tokenId, alice.account, decimal("1.0")),
      ],
    ),
  ).toSucceed();

  const escrow = await localRead(ctx, alice.account, {{camel_name}}.escrowAccount(tokenId));
  expect(
    await runTx(
      ctx,
      alice,
      {{camel_name}}.listNft(tokenId, alice.account, decimal("5.0")),
      [ledger.cap.TRANSFER(tokenId, alice.account, escrow, decimal("1.0"))],
    ),
  ).toSucceed();

  const cancelled = await runTx(
    ctx,
    alice,
    {{camel_name}}.cancelListing(tokenId, alice.account),
    [{{camel_name}}.cap.SELLER(tokenId, alice.account)],
  );
  expect(cancelled).toSucceed();
  expect(cancelled).toEmit({{camel_name}}.event.LISTING_CANCELLED, [tokenId, alice.account]);

  const transferred = await runTx(
    ctx,
    alice,
    {{camel_name}}.transferNft(tokenId, alice.account, bob.account, bobGuard),
    [ledger.cap.TRANSFER(tokenId, alice.account, bob.account, decimal("1.0"))],
  );
  expect(transferred).toSucceed();
  expect(transferred).toEmit({{camel_name}}.event.NFT_TRANSFERRED, [tokenId, alice.account, bob.account]);

  const bobBalance = await localRead(ctx, bob.account, ledger.getBalance(tokenId, bob.account));
  expect(compareDecimal(bobBalance, "1")).toBe(0);
  const owner = await localRead(ctx, bob.account, {{camel_name}}.ownerOf(tokenId));
  expect(owner).toBe(bob.account);
});
