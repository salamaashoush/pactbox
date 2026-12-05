import { useState } from "react";
import { ConnectButton, type SendTransactionOutcome, usePact } from "@pact-toolbox/react";

import { styles } from "./styles.js";
import { TodoForm } from "./TodoForm.js";
import { TodoItem } from "./TodoItem.js";
import { useTodos } from "./useTodos.js";

interface Status {
  readonly tone: "info" | "ok" | "err";
  readonly text: string;
}

export function TodoApp() {
  const { network, chainId } = usePact();
  const todos = useTodos();
  const [connectOpen, setConnectOpen] = useState(false);
  const [status, setStatus] = useState<Status | null>(null);
  const connected = todos.owner !== null;

  async function sign(done: string, action: () => Promise<SendTransactionOutcome>): Promise<boolean> {
    setStatus({ tone: "info", text: "Waiting for wallet signature…" });
    try {
      const outcome = await action();
      setStatus({ tone: "ok", text: `${done} · ${outcome.gas} gas · ${outcome.requestKey.slice(0, 12)}…` });
      return true;
    } catch (err) {
      setStatus({ tone: "err", text: err instanceof Error ? err.message : String(err) });
      return false;
    }
  }

  async function add(title: string): Promise<boolean> {
    if (!connected) {
      setConnectOpen(true);
      return false;
    }
    return sign(`Added "${title}"`, () => todos.create(title));
  }

  const open = todos.todos.filter((todo) => !todo.completed).length;

  return (
    <div style={styles.page}>
      <header style={styles.header}>
        <div style={styles.brand}>
          <span style={styles.logo}>P</span>
          <div>
            <div style={styles.title}>{{name}}</div>
            <div style={styles.meta}>
              <span style={styles.dot} />
              <span>{network.id}</span>
              <span>·</span>
              <span>Chain {chainId}</span>
            </div>
          </div>
        </div>
        <ConnectButton connectOpen={connectOpen} onConnectOpenChange={setConnectOpen} />
      </header>

      <main style={styles.card}>
        <div style={styles.cardHead}>
          <strong style={styles.cardTitle}>
            {connected ? `Your todos · ${open} open of ${todos.todos.length}` : "Your todos"}
          </strong>
          <button
            type="button"
            style={styles.ghostBtn}
            disabled={!connected || todos.loading}
            onClick={() => void todos.refresh()}
          >
            {todos.loading ? "Reading…" : "Refresh"}
          </button>
        </div>

        <TodoForm connected={connected} pending={todos.pending} onAdd={add} />

        {!connected ? (
          <p style={styles.muted}>Connect a wallet to see and change its todos.</p>
        ) : todos.error !== null ? (
          <p style={{ ...styles.muted, ...styles.hintError }}>{todos.error.message}</p>
        ) : todos.todos.length === 0 ? (
          <p style={styles.muted}>{todos.loading ? "Reading your todos…" : "Nothing to do yet. Add a todo above."}</p>
        ) : (
          <ul style={styles.list}>
            {todos.todos.map((todo) => (
              <TodoItem
                key={todo.id}
                todo={todo}
                pending={todos.pending}
                onToggle={() =>
                  void sign(todo.completed ? `Reopened "${todo.title}"` : `Completed "${todo.title}"`, () =>
                    todos.toggle(todo.id),
                  )
                }
                onRename={(title) => sign(`Renamed to "${title}"`, () => todos.rename(todo.id, title))}
                onRemove={() => void sign(`Removed "${todo.title}"`, () => todos.remove(todo.id))}
              />
            ))}
          </ul>
        )}

        {status !== null && (
          <div role="status" style={{ ...styles.status, ...styles[status.tone] }}>
            {status.text}
          </div>
        )}
      </main>
    </div>
  );
}
