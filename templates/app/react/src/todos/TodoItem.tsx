import { type KeyboardEvent, useState } from "react";

import { styles } from "./styles.js";
import { type Todo, titleProblem } from "./useTodos.js";

export interface TodoItemProps {
  readonly todo: Todo;
  readonly pending: boolean;
  readonly onToggle: () => void;
  /** Resolves to whether the todo was renamed, so editing ends only then. */
  readonly onRename: (title: string) => Promise<boolean>;
  readonly onRemove: () => void;
}

export function TodoItem({ todo, pending, onToggle, onRename, onRemove }: TodoItemProps) {
  const [draft, setDraft] = useState<string | null>(null);
  const problem = draft === null ? null : titleProblem(draft);

  async function save() {
    if (draft === null || problem !== null) return;
    const title = draft.trim();
    if (title === todo.title || (await onRename(title))) setDraft(null);
  }

  function onKey(e: KeyboardEvent<HTMLInputElement>) {
    if (e.key === "Enter") void save();
    if (e.key === "Escape") setDraft(null);
  }

  return (
    <li style={styles.item}>
      <input
        type="checkbox"
        aria-label={todo.completed ? `Reopen ${todo.title}` : `Complete ${todo.title}`}
        style={styles.checkbox}
        checked={todo.completed}
        disabled={pending}
        onChange={onToggle}
      />
      {draft === null ? (
        <span
          style={todo.completed ? styles.itemDone : styles.itemTitle}
          title="Double-click to rename"
          onDoubleClick={() => setDraft(todo.title)}
        >
          {todo.title}
        </span>
      ) : (
        <input
          aria-label={`Rename ${todo.title}`}
          aria-invalid={problem !== null}
          title={problem ?? undefined}
          style={problem === null ? styles.editInput : styles.editInvalid}
          value={draft}
          autoFocus
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={onKey}
        />
      )}
      <div style={styles.itemActions}>
        {draft === null ? (
          <button type="button" style={styles.ghostBtn} disabled={pending} onClick={() => setDraft(todo.title)}>
            Rename
          </button>
        ) : (
          <>
            <button type="button" style={styles.ghostBtn} disabled={pending || problem !== null} onClick={() => void save()}>
              Save
            </button>
            <button type="button" style={styles.ghostBtn} onClick={() => setDraft(null)}>
              Cancel
            </button>
          </>
        )}
        <button type="button" style={styles.dangerBtn} disabled={pending} onClick={onRemove}>
          Remove
        </button>
      </div>
    </li>
  );
}
