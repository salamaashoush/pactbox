/// <reference types="{{test_runner_pkg}}/client" />
import { expect, test } from "{{test_runner_pkg}}";
import type { TestAccount, TestFixtures } from "@pact-toolbox/test";
import { type Capability, type Transaction, keyset } from "@pact-toolbox/wasm";

import { coin, {{camel_name}} } from "../src/pact/index.js";

const CHAIN = "0";
const LIST_GAS_LIMIT = 100_000;

function accountOf(accounts: TestFixtures["accounts"], name: string): TestAccount {
  const found = accounts[name];
  if (found === undefined) throw new Error(`Missing test account "${name}" in pact.toml`);
  return found;
}

async function runTx<R>(
  ctx: Pick<TestFixtures, "client" | "network">,
  signer: TestAccount,
  tx: Transaction<R>,
  caps: readonly Capability[],
) {
  const command = tx
    .signer(signer.keysetKey, [coin.cap.GAS(), ...caps])
    .meta({ chainId: CHAIN, sender: signer.account })
    .build(ctx.network);
  const [descriptor] = await ctx.client.send(signer.sign(command));
  if (descriptor === undefined) throw new Error("Node did not return a request key");
  return ctx.client.listen<R>(descriptor);
}

async function listTodos(ctx: Pick<TestFixtures, "client" | "network">, owner: string) {
  const command = {{camel_name}}
    .getTodos(owner)
    .meta({ chainId: CHAIN, sender: owner, gasLimit: LIST_GAS_LIMIT })
    .build(ctx.network);
  return ctx.client.local(command, { preflight: false, signatureVerification: false });
}

test("creates a todo and lists it for its owner", async ({ accounts, client, network }) => {
  const alice = accountOf(accounts, "alice");
  const guard = keyset([alice.keysetKey]);

  const created = await runTx(
    { client, network },
    alice,
    {{camel_name}}.createTodo(alice.account, "milk", "Buy milk", guard),
    [{{camel_name}}.cap.OWNER(alice.account, "milk")],
  );

  expect(created).toSucceed();
  expect(created).toEmit({{camel_name}}.event.TODO_CREATED, [alice.account, "milk", "Buy milk"]);

  const listed = await listTodos({ client, network }, alice.account);
  expect(listed).toSucceed();
  if (listed.result.status === "success") {
    expect(listed.result.data).toHaveLength(1);
    expect(listed.result.data[0]?.id).toBe("milk");
    expect(listed.result.data[0]?.title).toBe("Buy milk");
    expect(listed.result.data[0]?.completed).toBe(false);
  }
});

test("starts each test on a fresh isolated network state", async ({ accounts, client, network }) => {
  const alice = accountOf(accounts, "alice");
  const listed = await listTodos({ client, network }, alice.account);
  expect(listed).toSucceed();
  if (listed.result.status === "success") {
    expect(listed.result.data).toEqual([]);
  }
});

test("toggles, renames, and removes a todo", async ({ accounts, client, network }) => {
  const alice = accountOf(accounts, "alice");
  const guard = keyset([alice.keysetKey]);

  const created = await runTx(
    { client, network },
    alice,
    {{camel_name}}.createTodo(alice.account, "bread", "Bake bread", guard),
    [{{camel_name}}.cap.OWNER(alice.account, "bread")],
  );
  expect(created).toSucceed();

  const completed = await runTx(
    { client, network },
    alice,
    {{camel_name}}.toggleTodo(alice.account, "bread"),
    [{{camel_name}}.cap.OWNER(alice.account, "bread")],
  );
  expect(completed).toSucceed();
  expect(completed).toEmit({{camel_name}}.event.TODO_TOGGLED, [alice.account, "bread", true]);
  if (completed.result.status === "success") {
    expect(completed.result.data).toBe(true);
  }

  const reopened = await runTx(
    { client, network },
    alice,
    {{camel_name}}.toggleTodo(alice.account, "bread"),
    [{{camel_name}}.cap.OWNER(alice.account, "bread")],
  );
  expect(reopened).toSucceed();
  if (reopened.result.status === "success") {
    expect(reopened.result.data).toBe(false);
  }

  const renamed = await runTx(
    { client, network },
    alice,
    {{camel_name}}.renameTodo(alice.account, "bread", "Bake sourdough"),
    [{{camel_name}}.cap.OWNER(alice.account, "bread")],
  );
  expect(renamed).toSucceed();
  expect(renamed).toEmit({{camel_name}}.event.TODO_RENAMED, [alice.account, "bread", "Bake sourdough"]);

  const readBack = await client.local(
    {{camel_name}}.getTodo(alice.account, "bread").meta({ chainId: CHAIN, sender: alice.account }).build(network),
    { preflight: false, signatureVerification: false },
  );
  expect(readBack).toSucceed();
  if (readBack.result.status === "success") {
    expect(readBack.result.data.title).toBe("Bake sourdough");
  }

  const removed = await runTx(
    { client, network },
    alice,
    {{camel_name}}.removeTodo(alice.account, "bread"),
    [{{camel_name}}.cap.OWNER(alice.account, "bread")],
  );
  expect(removed).toSucceed();
  expect(removed).toEmit({{camel_name}}.event.TODO_REMOVED, [alice.account, "bread"]);

  const listed = await listTodos({ client, network }, alice.account);
  expect(listed).toSucceed();
  if (listed.result.status === "success") {
    expect(listed.result.data).toEqual([]);
  }

  const afterRemove = await client.local(
    {{camel_name}}.getTodo(alice.account, "bread").meta({ chainId: CHAIN, sender: alice.account }).build(network),
    { preflight: false, signatureVerification: false },
  );
  expect(afterRemove).toFail("No todo bread");
});

test("refuses changes from an unauthorized account", async ({ accounts, client, network }) => {
  const alice = accountOf(accounts, "alice");
  const bob = accountOf(accounts, "bob");

  const created = await runTx(
    { client, network },
    alice,
    {{camel_name}}.createTodo(alice.account, "secret", "Alice only", keyset([alice.keysetKey])),
    [{{camel_name}}.cap.OWNER(alice.account, "secret")],
  );
  expect(created).toSucceed();

  const toggleAttempt = await runTx(
    { client, network },
    bob,
    {{camel_name}}.toggleTodo(alice.account, "secret"),
    [{{camel_name}}.cap.OWNER(alice.account, "secret")],
  );
  expect(toggleAttempt).toFail("Keyset failure");

  const renameAttempt = await runTx(
    { client, network },
    bob,
    {{camel_name}}.renameTodo(alice.account, "secret", "Hijacked"),
    [{{camel_name}}.cap.OWNER(alice.account, "secret")],
  );
  expect(renameAttempt).toFail("Keyset failure");

  const removeAttempt = await runTx(
    { client, network },
    bob,
    {{camel_name}}.removeTodo(alice.account, "secret"),
    [{{camel_name}}.cap.OWNER(alice.account, "secret")],
  );
  expect(removeAttempt).toFail("Keyset failure");
});

test("enforces title length limits", async ({ accounts, client, network }) => {
  const alice = accountOf(accounts, "alice");
  const guard = keyset([alice.keysetKey]);
  const maxLen = Number({{camel_name}}.constants.MAX_TITLE_LENGTH);

  const emptyTitle = await runTx(
    { client, network },
    alice,
    {{camel_name}}.createTodo(alice.account, "empty", "", guard),
    [{{camel_name}}.cap.OWNER(alice.account, "empty")],
  );
  expect(emptyTitle).toFail("A todo needs a title");

  const tooLong = await runTx(
    { client, network },
    alice,
    {{camel_name}}.createTodo(alice.account, "long", "x".repeat(maxLen + 1), guard),
    [{{camel_name}}.cap.OWNER(alice.account, "long")],
  );
  expect(tooLong).toFail(`A title has at most ${maxLen} characters`);

  const exactMax = await runTx(
    { client, network },
    alice,
    {{camel_name}}.createTodo(alice.account, "exact", "x".repeat(maxLen), guard),
    [{{camel_name}}.cap.OWNER(alice.account, "exact")],
  );
  expect(exactMax).toSucceed();
});
