import { type FormEvent, useCallback, useMemo, useState } from "react";
import { useAccount } from "@pact-toolbox/react";

import { DappShell, StatCard, Tabs, ui } from "./ui.js";
import { MAX_TITLE_LENGTH, type Todo, titleProblem, useTodos } from "./useTodos.js";

type Filter = "all" | "active" | "completed";

export function AppView() {
  const { isConnected } = useAccount();
  const [connectOpen, setConnectOpen] = useState(false);
  const openConnect = useCallback(() => setConnectOpen(true), []);

  const {
    todos,
    isLoading,
    error,
    isPending,
    status,
    dismissStatus,
    activity,
    refetch,
    add,
    toggle,
    rename,
    remove,
    clearCompleted,
  } = useTodos(openConnect);

  const [draft, setDraft] = useState("");
  const [draftTouched, setDraftTouched] = useState(false);
  const [filter, setFilter] = useState<Filter>("all");
  const [search, setSearch] = useState("");
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState("");

  const totalCount = todos.length;
  const completedCount = useMemo(() => todos.filter((t) => t.completed).length, [todos]);
  const activeCount = totalCount - completedCount;
  const completionPct = totalCount === 0 ? 0 : Math.round((completedCount / totalCount) * 100);

  const visibleTodos = useMemo(() => {
    const q = search.trim().toLowerCase();
    return todos.filter((todo) => {
      if (filter === "active" && todo.completed) return false;
      if (filter === "completed" && !todo.completed) return false;
      if (q.length > 0 && !todo.title.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [todos, filter, search]);

  const draftLength = [...draft.trim()].length;
  const draftError = draftTouched ? titleProblem(draft) : null;
  const isOverLimit = [...draft].length > MAX_TITLE_LENGTH;

  async function handleAdd(e: FormEvent) {
    e.preventDefault();
    if (!isConnected) {
      openConnect();
      return;
    }
    setDraftTouched(true);
    if (titleProblem(draft) !== null) return;
    const ok = await add(draft);
    if (ok) {
      setDraft("");
      setDraftTouched(false);
    }
  }

  function startEdit(todo: Todo) {
    setEditingId(todo.id);
    setEditDraft(todo.title);
  }

  function cancelEdit() {
    setEditingId(null);
    setEditDraft("");
  }

  async function commitEdit(todo: Todo) {
    if (titleProblem(editDraft) !== null) return;
    const ok = await rename(todo, editDraft);
    if (ok) cancelEdit();
  }

  return (
    <DappShell
      badge="Pact 5 Todo"
      icon="✓"
      subtitle="Per-account on-chain todo list guarded by your wallet keyset."
      connectOpen={connectOpen}
      onConnectOpenChange={setConnectOpen}
      status={status}
      onDismissStatus={dismissStatus}
    >
      <section style={ui.statGrid} aria-label="Todo statistics">
        <StatCard label="Total" value={totalCount} sub="On-chain items" />
        <StatCard label="Active" value={activeCount} sub="Still open" />
        <StatCard label="Completed" value={completedCount} sub="Marked done" />
        <StatCard
          label="Completion"
          value={`${completionPct}%`}
          sub={
            <div style={{ ...ui.progressTrack, marginTop: 4 }} aria-label={`${completionPct}% completed`}>
              <div style={{ ...ui.progressFill, width: `${completionPct}%` }} />
            </div>
          }
        />
      </section>

      <section style={ui.card}>
        <div style={ui.cardHead}>
          <h2 style={ui.cardTitle}>New Todo</h2>
          <span
            style={{
              ...ui.badge,
              ...(isOverLimit ? ui.badgeErr : draftLength > 0 ? ui.badgeAccent : {}),
            }}
          >
            {[...draft].length} / {MAX_TITLE_LENGTH}
          </span>
        </div>

        <form onSubmit={(e) => void handleAdd(e)} noValidate>
          <div style={ui.row}>
            <input
              value={draft}
              onChange={(e) => {
                setDraft(e.target.value);
                if (draftTouched && titleProblem(e.target.value) === null) {
                  setDraftTouched(false);
                }
              }}
              placeholder="What needs doing on-chain?"
              aria-label="New todo title"
              aria-invalid={draftError !== null || isOverLimit}
              style={{
                ...ui.input,
                flex: 1,
                ...(draftError !== null || isOverLimit ? ui.inputError : {}),
              }}
            />
            <button type="submit" disabled={isPending} style={ui.primaryBtn}>
              {isConnected ? (isPending ? "Signing…" : "Add Todo") : "Connect & Add"}
            </button>
          </div>
          {draftError !== null && (
            <p role="alert" style={{ ...ui.muted, color: "#f87171", marginTop: 6, fontSize: 12 }}>
              {draftError}
            </p>
          )}
        </form>
      </section>

      <section style={ui.card}>
        <div style={ui.cardHead}>
          <Tabs<Filter>
            active={filter}
            onChange={setFilter}
            items={[
              { id: "all", label: `All (${totalCount})` },
              { id: "active", label: `Active (${activeCount})` },
              { id: "completed", label: `Completed (${completedCount})` },
            ]}
          />
          <div style={ui.row}>
            {completedCount > 0 && (
              <button
                type="button"
                disabled={isPending || !isConnected}
                onClick={() => void clearCompleted()}
                style={ui.dangerBtn}
              >
                Clear Completed ({completedCount})
              </button>
            )}
            <button
              type="button"
              disabled={!isConnected || isLoading}
              onClick={() => void refetch()}
              style={ui.ghostBtn}
            >
              {isLoading ? "Reading…" : "Refresh"}
            </button>
          </div>
        </div>

        <input
          type="search"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder="Search todos…"
          aria-label="Search todos"
          style={ui.input}
        />

        {!isConnected ? (
          <div style={ui.empty}>Connect a wallet to view and manage your on-chain todos.</div>
        ) : error !== null ? (
          <div style={{ ...ui.empty, color: "#f87171", border: "1px dashed rgba(239, 68, 68, 0.35)" }}>
            {error.message}
          </div>
        ) : visibleTodos.length === 0 ? (
          <div style={ui.empty}>
            {isLoading
              ? "Reading todos from chain…"
              : totalCount === 0
                ? "Nothing to do yet. Add your first todo above."
                : "No todos match the current filter."}
          </div>
        ) : (
          <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
            {visibleTodos.map((todo) => {
              const isEditing = editingId === todo.id;
              const editProblem = isEditing ? titleProblem(editDraft) : null;
              return (
                <div
                  key={todo.id}
                  style={{
                    ...ui.item,
                    flexDirection: "row",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 10,
                  }}
                >
                  <div style={{ display: "flex", alignItems: "center", gap: 10, flex: 1, minWidth: 0 }}>
                    <input
                      type="checkbox"
                      checked={todo.completed}
                      disabled={isPending}
                      aria-label={todo.completed ? `Reopen ${todo.title}` : `Complete ${todo.title}`}
                      onChange={() => void toggle(todo)}
                      style={{ width: 16, height: 16, cursor: "pointer", accentColor: "var(--dapp-accent, #2563eb)" }}
                    />
                    {isEditing ? (
                      <input
                        value={editDraft}
                        autoFocus
                        aria-label={`Rename ${todo.title}`}
                        aria-invalid={editProblem !== null}
                        onChange={(e) => setEditDraft(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") {
                            e.preventDefault();
                            void commitEdit(todo);
                          }
                          if (e.key === "Escape") {
                            e.preventDefault();
                            cancelEdit();
                          }
                        }}
                        style={{
                          ...ui.input,
                          padding: "5px 9px",
                          ...(editProblem !== null ? ui.inputError : {}),
                        }}
                      />
                    ) : (
                      <span
                        title="Double-click to rename"
                        onDoubleClick={() => startEdit(todo)}
                        style={{
                          flex: 1,
                          fontSize: 14,
                          wordBreak: "break-word",
                          cursor: "text",
                          color: todo.completed ? "var(--dapp-muted, #a1a1aa)" : "var(--dapp-fg, #f4f4f5)",
                          textDecoration: todo.completed ? "line-through" : "none",
                        }}
                      >
                        {todo.title}
                      </span>
                    )}
                  </div>

                  <div style={ui.row}>
                    {isEditing ? (
                      <>
                        <button
                          type="button"
                          disabled={isPending || editProblem !== null}
                          onClick={() => void commitEdit(todo)}
                          style={ui.successBtn}
                        >
                          Save
                        </button>
                        <button type="button" onClick={cancelEdit} style={ui.ghostBtn}>
                          Cancel
                        </button>
                      </>
                    ) : (
                      <button
                        type="button"
                        disabled={isPending}
                        onClick={() => startEdit(todo)}
                        style={ui.ghostBtn}
                      >
                        Rename
                      </button>
                    )}
                    <button
                      type="button"
                      disabled={isPending}
                      onClick={() => void remove(todo)}
                      style={ui.dangerBtn}
                    >
                      Remove
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </section>

      {activity.length > 0 && (
        <section style={ui.card} aria-label="Recent activity">
          <div style={ui.cardHead}>
            <h2 style={ui.cardTitle}>Recent Activity</h2>
            <span style={ui.badge}>Last {activity.length} signed</span>
          </div>
          <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
            {activity.map((entry) => (
              <div key={entry.id} style={{ ...ui.item, flexDirection: "row", alignItems: "center", justifyContent: "space-between" }}>
                <span style={{ fontSize: 13 }}>{entry.action}</span>
                <span style={{ ...ui.mono, color: "var(--dapp-muted, #a1a1aa)" }}>
                  {entry.gas} gas · {entry.requestKey.slice(0, 12)}…
                </span>
              </div>
            ))}
          </div>
        </section>
      )}
    </DappShell>
  );
}
