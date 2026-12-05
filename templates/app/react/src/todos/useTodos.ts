import { useCallback } from "react";
import {
  type SendTransactionOutcome,
  useAccount,
  useLocalRead,
  usePact,
  useSendTransaction,
} from "@pact-toolbox/react";
import type { Transaction } from "@pact-toolbox/wasm";

import { coin, {{camel_name}} } from "../pact/index.js";
import type { Todo } from "../pact/{{name}}.js";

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

export interface Todos {
  /** The connected account, whose todos these are; `null` before a wallet connects. */
  readonly owner: string | null;
  /** Oldest first. */
  readonly todos: readonly Todo[];
  readonly loading: boolean;
  readonly error: Error | null;
  readonly pending: boolean;
  readonly refresh: () => Promise<void>;
  readonly create: (title: string) => Promise<SendTransactionOutcome>;
  readonly toggle: (id: string) => Promise<SendTransactionOutcome>;
  readonly rename: (id: string, title: string) => Promise<SendTransactionOutcome>;
  readonly remove: (id: string) => Promise<SendTransactionOutcome>;
}

/**
 * The connected account's todos, read with /local and read again after
 * each transaction and redeploy, and the changes it can sign.
 */
export function useTodos(): Todos {
  const { network, chainId } = usePact();
  const { address: owner, publicKey } = useAccount();
  const read = useLocalRead(
    () => (owner === null ? null : {{camel_name}}.getTodos(owner).meta({ chainId, sender: owner, gasLimit: LIST_GAS_LIMIT }).build(network)),
    [owner, chainId, network],
  );
  const { send, isPending } = useSendTransaction();

  const change = useCallback(
    (id: string, call: (owner: string, publicKey: string) => Transaction) => {
      if (owner === null || publicKey === null) {
        return Promise.reject(new Error("Connect a wallet with a signing key first."));
      }
      const command = call(owner, publicKey)
        .signer(publicKey, [coin.cap.GAS(), {{camel_name}}.cap.OWNER(owner, id)])
        .meta({ chainId, sender: owner })
        .build(network);
      return send(command);
    },
    [owner, publicKey, chainId, network, send],
  );

  return {
    owner,
    todos: [...(read.data ?? [])].sort((a, b) => a.id.localeCompare(b.id)),
    loading: read.isLoading,
    error: read.error,
    pending: isPending,
    refresh: read.refetch,
    create: (title) => {
      const id = newId();
      return change(id, (owner, publicKey) =>
        {{camel_name}}.createTodo(owner, id, title, { keys: [publicKey], pred: "keys-all" }),
      );
    },
    toggle: (id) => change(id, (owner) => {{camel_name}}.toggleTodo(owner, id)),
    rename: (id, title) => change(id, (owner) => {{camel_name}}.renameTodo(owner, id, title)),
    remove: (id) => change(id, (owner) => {{camel_name}}.removeTodo(owner, id)),
  };
}
