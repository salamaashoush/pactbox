/// <reference types="@pact-toolbox/unplugin/client" />
import { WalletRegistry } from "@pact-toolbox/wallet";
import { chainweaverWallet } from "@pact-toolbox/wallet-chainweaver";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { mountConnectButton } from "@pact-toolbox/wallet-ui";
import { createClient } from "@pact-toolbox/wasm";
import { chains, network, onDeployed } from "virtual:pact-toolbox/network";

import {
  type Owner,
  type Todo,
  type TodoChain,
  createTodo,
  readBalance,
  readTodos,
  removeTodo,
  renameTodo,
  toggleTodo,
} from "./todos.js";
import { type TodoState, mountTodoView } from "./view.js";

const registry = new WalletRegistry([eckoWallet(), chainweaverWallet()], {
  storageKey: "pact-app:{{name}}:wallet",
});

const chain: TodoChain = {
  client: createClient(network),
  network,
  chainId: String(chains[0] ?? 0),
  sign: async (command) => {
    const [signed] = await registry.sign([command]);
    if (signed === undefined) throw new Error("The wallet returned no signed command");
    return signed;
  },
};

const header = document.getElementById("network");
if (header !== null) header.textContent = `${network.id} · Chain ${chain.chainId}`;

const slot = document.getElementById("wallet");
const wallet =
  slot === null
    ? null
    : mountConnectButton(slot, {
        registry,
        networkId: network.id,
        branding: { appName: "{{name}}" },
        onConnectOpenChange: (open) => wallet?.update({ connectOpen: open }),
      });

let state: TodoState = { connected: false, todos: [], loading: false, pending: false, error: null, status: null };
let reads = 0;

function owner(): Owner | null {
  const account = registry.account;
  const publicKey = account?.keys?.[0]?.keysetKey ?? account?.publicKeys[0];
  return account === null || publicKey === undefined ? null : { account: account.accountName, publicKey };
}

function set(change: Partial<TodoState>) {
  state = { ...state, ...change };
  draw(state);
}

async function refresh() {
  const read = ++reads;
  const who = owner();
  if (who === null) {
    set({ connected: false, todos: [], loading: false, error: null });
    wallet?.update({ balance: undefined });
    return;
  }
  set({ connected: true, loading: true });
  try {
    const [todos, balance] = await Promise.all([readTodos(chain, who.account), readBalance(chain, who.account)]);
    if (read === reads) set({ todos, loading: false, error: null });
    wallet?.update({ balance });
  } catch (error) {
    if (read === reads) set({ loading: false, error: error instanceof Error ? error.message : String(error) });
  }
}

async function sign(done: string, action: (owner: Owner) => Promise<{ readonly gas: number }>): Promise<boolean> {
  const who = owner();
  if (who === null) {
    wallet?.update({ connectOpen: true });
    return false;
  }
  set({ pending: true, status: { tone: "info", text: "Waiting for wallet signature…" } });
  try {
    const outcome = await action(who);
    set({ pending: false, status: { tone: "ok", text: `${done} · ${outcome.gas} gas` } });
    await refresh();
    return true;
  } catch (error) {
    set({ pending: false, status: { tone: "err", text: error instanceof Error ? error.message : String(error) } });
    return false;
  }
}

const root = document.getElementById("todos");
const draw =
  root === null
    ? () => {}
    : mountTodoView(root, {
        add: (title) => sign(`Added "${title}"`, (who) => createTodo(chain, who, title)),
        toggle: (todo: Todo) =>
          void sign(todo.completed ? `Reopened "${todo.title}"` : `Completed "${todo.title}"`, (who) =>
            toggleTodo(chain, who, todo.id),
          ),
        rename: (todo, title) => sign(`Renamed to "${title}"`, (who) => renameTodo(chain, who, todo.id, title)),
        remove: (todo) => void sign(`Removed "${todo.title}"`, (who) => removeTodo(chain, who, todo.id)),
        refresh: () => void refresh(),
      });

registry.onChange(() => void refresh());
onDeployed(() => void refresh());
void registry.reconnect(network.id).catch(() => {});
void refresh();
