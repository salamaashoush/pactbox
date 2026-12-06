/// <reference types="@pact-toolbox/rstest/client" />
import type { Command, Network, Transaction } from "@pact-toolbox/wasm";
import { expect, test } from "@pact-toolbox/rstest";

import { coin, {{camel_name}} } from "../src/pact/index.js";

interface Chain {
  readonly network: Network;
  readonly client: {
    send(command: Command): Promise<readonly { readonly requestKey: string }[]>;
    listen(request: { readonly requestKey: string }): Promise<unknown>;
    local(command: Command): Promise<{ readonly result: { readonly status: string; readonly data?: unknown } }>;
  };
}

interface Signer {
  readonly account: string;
  /** The key as a keyset holds it, which names an SLH-DSA key's scheme. */
  readonly keysetKey: string;
  sign<C extends Command>(command: C): C;
}

/** Sends `call` signed by `signer`, its signature scoped to gas and to `owner`'s todo `id`. */
async function send({ network, client }: Chain, signer: Signer, owner: string, id: string, call: Transaction) {
  const command = call
    .signer(signer.keysetKey, [coin.cap.GAS(), {{camel_name}}.cap.OWNER(owner, id)])
    .meta({ chainId: "0", sender: signer.account })
    .build(network);
  const [sent] = await client.send(signer.sign(command));
  return client.listen(sent!);
}

/** `owner`'s todos, read through /local, where select's 40,000 gas fits a raised limit. */
async function todosOf({ network, client }: Chain, owner: string) {
  const command = {{camel_name}}.getTodos(owner).meta({ chainId: "0", sender: owner, gasLimit: 100_000 }).build(network);
  const read = await client.local(command);
  expect(read).toSucceed();
  return read.result.data;
}

/** Creates `signer`'s todo `id`, guarded by the signer's own key. */
function create(chain: Chain, signer: Signer, id: string, title: string) {
  const guard = { keys: [signer.keysetKey], pred: "keys-all" };
  return send(chain, signer, signer.account, id, {{camel_name}}.createTodo(signer.account, id, title, guard));
}

test("creates a todo and lists it", async ({ network, client, accounts }) => {
  const chain = { network, client };
  const { alice } = accounts;

  const created = await create(chain, alice, "milk", "Buy milk");
  expect(created).toSucceed();
  expect(created).toEmit({{camel_name}}.event.TODO_CREATED, [alice.account, "milk", "Buy milk"]);

  expect(await todosOf(chain, alice.account)).toEqual([
    expect.objectContaining({ id: "milk", owner: alice.account, title: "Buy milk", completed: false }),
  ]);
});

test("starts every test on a fresh network: the todo the first test created is gone", async ({
  network,
  client,
  accounts,
}) => {
  expect(await todosOf({ network, client }, accounts.alice.account)).toEqual([]);
});

test("toggles, renames and removes a todo", async ({ network, client, accounts }) => {
  const chain = { network, client };
  const { alice } = accounts;
  expect(await create(chain, alice, "milk", "Buy milk")).toSucceed();

  const toggled = await send(chain, alice, alice.account, "milk", {{camel_name}}.toggleTodo(alice.account, "milk"));
  expect(toggled).toEmit({{camel_name}}.event.TODO_TOGGLED, [alice.account, "milk", true]);

  const renamed = await send(
    chain,
    alice,
    alice.account,
    "milk",
    {{camel_name}}.renameTodo(alice.account, "milk", "Buy oat milk"),
  );
  expect(renamed).toEmit({{camel_name}}.event.TODO_RENAMED, [alice.account, "milk", "Buy oat milk"]);
  expect(await todosOf(chain, alice.account)).toEqual([
    expect.objectContaining({ id: "milk", title: "Buy oat milk", completed: true }),
  ]);

  const removed = await send(chain, alice, alice.account, "milk", {{camel_name}}.removeTodo(alice.account, "milk"));
  expect(removed).toEmit({{camel_name}}.event.TODO_REMOVED, [alice.account, "milk"]);
  expect(await todosOf(chain, alice.account)).toEqual([]);
});

test("another account cannot change a todo", async ({ network, client, accounts }) => {
  const chain = { network, client };
  const { alice, bob } = accounts;
  expect(await create(chain, alice, "milk", "Buy milk")).toSucceed();

  const toggled = await send(chain, bob, alice.account, "milk", {{camel_name}}.toggleTodo(alice.account, "milk"));
  expect(toggled).toFail("Keyset failure");
  const removed = await send(chain, bob, alice.account, "milk", {{camel_name}}.removeTodo(alice.account, "milk"));
  expect(removed).toFail("Keyset failure");

  expect(await todosOf(chain, alice.account)).toEqual([
    expect.objectContaining({ id: "milk", completed: false }),
  ]);
});

test("refuses an empty or too long title", async ({ network, client, accounts }) => {
  const chain = { network, client };
  const { alice } = accounts;
  const longest = Number({{camel_name}}.constants.MAX_TITLE_LENGTH);

  expect(await create(chain, alice, "empty", "")).toFail("A todo needs a title");
  expect(await create(chain, alice, "long", "x".repeat(longest + 1))).toFail(
    `A title has at most ${longest} characters`,
  );
  expect(await create(chain, alice, "longest", "x".repeat(longest))).toSucceed();
});
