import { useCallback, useMemo, useState } from "react";
import { useAccount, useLocalRead, useSendTransaction } from "@pact-toolbox/react";
import { type Transaction, keyset } from "@pact-toolbox/wasm";

import { coin, {{camel_name}} } from "../pact/index.js";
import type { Todo } from "../pact/{{name}}.js";
import { type TxStatus, formatTxError, formatTxOutcome } from "./ui.js";

export type { Todo };

export const MAX_TITLE_LENGTH = Number({{camel_name}}.constants.MAX_TITLE_LENGTH);

const MAX_ACTIVITY = 5;

export interface TodoActivity {
  readonly id: string;
  readonly action: string;
  readonly gas: number;
  readonly requestKey: string;
}

/** Returns why `title` cannot be saved, or `null` when valid. */
export function titleProblem(title: string): string | null {
  const trimmed = title.trim();
  if (trimmed.length === 0) return "Give the todo a title.";
  if ([...trimmed].length > MAX_TITLE_LENGTH) {
    return `A title has at most ${MAX_TITLE_LENGTH} characters.`;
  }
  return null;
}

function newId(): string {
  return `${Date.now().toString(36)}-${crypto.randomUUID().slice(0, 8)}`;
}

export function useTodos(onRequireWallet: () => void) {
  const { address, publicKey, isConnected } = useAccount();
  const { send, isPending } = useSendTransaction();
  const [status, setStatus] = useState<TxStatus | null>(null);
  const [activity, setActivity] = useState<readonly TodoActivity[]>([]);
  const [isClearing, setIsClearing] = useState(false);

  const read = useLocalRead<readonly Todo[]>(
    () => (address !== null ? {{camel_name}}.getTodos(address) : null),
    [address],
    { enabled: isConnected && address !== null, keepPreviousData: true },
  );

  const todos = useMemo(
    () => [...(read.data ?? [])].sort((a, b) => a.id.localeCompare(b.id)),
    [read.data],
  );

  const runChange = useCallback(
    async <R,>(label: string, id: string, call: (owner: string, key: string) => Transaction<R>): Promise<boolean> => {
      if (address === null || publicKey === null) {
        onRequireWallet();
        return false;
      }
      setStatus({ tone: "info", text: "Waiting for wallet signature…" });
      try {
        const tx = call(address, publicKey).signer(publicKey, [
          coin.cap.GAS(),
          {{camel_name}}.cap.OWNER(address, id),
        ]);
        const outcome = await send(tx);
        setStatus(formatTxOutcome(label, outcome));
        setActivity((prev) => [
          { id: `${outcome.requestKey}-${Date.now()}`, action: label, gas: outcome.gas, requestKey: outcome.requestKey },
          ...prev.slice(0, MAX_ACTIVITY - 1),
        ]);
        return true;
      } catch (err) {
        setStatus(formatTxError(err));
        return false;
      }
    },
    [address, publicKey, send, onRequireWallet],
  );

  const add = useCallback(
    async (rawTitle: string): Promise<boolean> => {
      const title = rawTitle.trim();
      const problem = titleProblem(title);
      if (problem !== null) {
        setStatus({ tone: "err", text: problem });
        return false;
      }
      const id = newId();
      return runChange(`Added "${title}"`, id, (owner, key) =>
        {{camel_name}}.createTodo(owner, id, title, keyset([key])),
      );
    },
    [runChange],
  );

  const toggle = useCallback(
    (todo: Todo) =>
      runChange(todo.completed ? `Reopened "${todo.title}"` : `Completed "${todo.title}"`, todo.id, (owner) =>
        {{camel_name}}.toggleTodo(owner, todo.id),
      ),
    [runChange],
  );

  const rename = useCallback(
    async (todo: Todo, rawTitle: string): Promise<boolean> => {
      const title = rawTitle.trim();
      const problem = titleProblem(title);
      if (problem !== null) {
        setStatus({ tone: "err", text: problem });
        return false;
      }
      if (title === todo.title) return true;
      return runChange(`Renamed to "${title}"`, todo.id, (owner) =>
        {{camel_name}}.renameTodo(owner, todo.id, title),
      );
    },
    [runChange],
  );

  const remove = useCallback(
    (todo: Todo) =>
      runChange(`Removed "${todo.title}"`, todo.id, (owner) => {{camel_name}}.removeTodo(owner, todo.id)),
    [runChange],
  );

  const clearCompleted = useCallback(async (): Promise<void> => {
    const done = todos.filter((t) => t.completed);
    if (done.length === 0) return;
    if (address === null || publicKey === null) {
      onRequireWallet();
      return;
    }
    setIsClearing(true);
    try {
      let cleared = 0;
      for (const todo of done) {
        const ok = await runChange(`Cleared "${todo.title}"`, todo.id, (owner) =>
          {{camel_name}}.removeTodo(owner, todo.id),
        );
        if (!ok) break;
        cleared += 1;
      }
      if (cleared > 0) {
        setStatus({
          tone: "ok",
          text: `Cleared ${cleared} completed ${cleared === 1 ? "todo" : "todos"}`,
        });
      }
    } finally {
      setIsClearing(false);
    }
  }, [todos, address, publicKey, onRequireWallet, runChange]);

  const dismissStatus = useCallback(() => setStatus(null), []);

  return {
    todos,
    isLoading: read.isLoading,
    error: read.error,
    isPending: isPending || isClearing,
    status,
    dismissStatus,
    activity,
    refetch: read.refetch,
    add,
    toggle,
    rename,
    remove,
    clearCompleted,
  };
}
