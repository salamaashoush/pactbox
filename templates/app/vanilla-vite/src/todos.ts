import type { Client, Command, Network, Result, Transaction } from "@pact-toolbox/wasm";

import { coin, {{camel_name}} } from "./pact/index.js";
import type { Todo } from "./pact/{{name}}.js";

export type { Todo };

// select costs 40,000 gas before it reads a row, far over the default limit
// of 2,500; /local charges nothing, so a listing can ask for this much.
const LIST_GAS_LIMIT = 100_000;

/** Why `title` cannot be a todo's title, or `null` when it can: the module's own rule. */
export function titleProblem(title: string): string | null {
  const longest = Number({{camel_name}}.constants.MAX_TITLE_LENGTH);
  if (title.trim().length === 0) return "Give the todo a title.";
  if ([...title].length > longest) return `A title has at most ${longest} characters.`;
  return null;
}

/** An id that sorts by creation time and has no colon, which the module refuses. */
function newId(): string {
  return `${Date.now().toString(36)}-${crypto.randomUUID().slice(0, 8)}`;
}

export interface Owner {
  readonly account: string;
  readonly publicKey: string;
}

export interface TodoChain {
  readonly client: Client;
  readonly network: Network;
  readonly chainId: string;
  /** Signs a command through the connected wallet. */
  readonly sign: (command: Command) => Promise<Command>;
}

/** `owner`'s todos, oldest first, read with /local. */
export async function readTodos({ client, network, chainId }: TodoChain, owner: string): Promise<readonly Todo[]> {
  const command = {{camel_name}}.getTodos(owner).meta({ chainId, sender: owner, gasLimit: LIST_GAS_LIMIT }).build(network);
  const read = await client.local(command, { preflight: false, signatureVerification: false });
  if (read.result.status !== "success") throw new Error(read.result.error.message);
  return [...read.result.data].sort((a, b) => a.id.localeCompare(b.id));
}

/** The account's balance on the chain, for the connect button. */
export async function readBalance({ client, network, chainId }: TodoChain, account: string): Promise<string> {
  const command = coin.getBalance(account).meta({ chainId, sender: account }).build(network);
  const read = await client.local(command, { preflight: false, signatureVerification: false });
  return read.result.status === "success" ? read.result.data : "0";
}

/** Signs and sends `call`, its signature scoped to gas and to `owner`'s todo `id`; resolves once it is mined. */
async function change({ client, network, chainId, sign }: TodoChain, owner: Owner, id: string, call: Transaction): Promise<Result> {
  const command = call
    .signer(owner.publicKey, [coin.cap.GAS(), {{camel_name}}.cap.OWNER(owner.account, id)])
    .meta({ chainId, sender: owner.account })
    .build(network);
  const [sent] = await client.send(await sign(command));
  if (sent === undefined) throw new Error("The node returned no request key");
  const result = await client.listen(sent);
  if (result.result.status !== "success") throw new Error(result.result.error.message);
  return result;
}

export function createTodo(chain: TodoChain, owner: Owner, title: string): Promise<Result> {
  const id = newId();
  const guard = { keys: [owner.publicKey], pred: "keys-all" };
  return change(chain, owner, id, {{camel_name}}.createTodo(owner.account, id, title, guard));
}

export function toggleTodo(chain: TodoChain, owner: Owner, id: string): Promise<Result> {
  return change(chain, owner, id, {{camel_name}}.toggleTodo(owner.account, id));
}

export function renameTodo(chain: TodoChain, owner: Owner, id: string, title: string): Promise<Result> {
  return change(chain, owner, id, {{camel_name}}.renameTodo(owner.account, id, title));
}

export function removeTodo(chain: TodoChain, owner: Owner, id: string): Promise<Result> {
  return change(chain, owner, id, {{camel_name}}.removeTodo(owner.account, id));
}
