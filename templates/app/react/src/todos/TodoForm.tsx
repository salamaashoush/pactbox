import { type FormEvent, useState } from "react";

import { styles } from "./styles.js";
import { titleProblem } from "./useTodos.js";

export interface TodoFormProps {
  readonly connected: boolean;
  readonly pending: boolean;
  /** Resolves to whether the todo was added, so the field clears only then. */
  readonly onAdd: (title: string) => Promise<boolean>;
}

export function TodoForm({ connected, pending, onAdd }: TodoFormProps) {
  const [title, setTitle] = useState("");
  const [touched, setTouched] = useState(false);
  const problem = titleProblem(title);
  const shown = touched ? problem : null;

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (connected) {
      setTouched(true);
      if (problem !== null) return;
    }
    if (await onAdd(title.trim())) {
      setTitle("");
      setTouched(false);
    }
  }

  return (
    <form onSubmit={(e) => void submit(e)} noValidate>
      <div style={styles.form}>
        <input
          aria-label="New todo"
          aria-invalid={shown !== null}
          style={shown === null ? styles.input : styles.inputInvalid}
          value={title}
          placeholder="What needs doing?"
          onChange={(e) => setTitle(e.target.value)}
        />
        <button type="submit" disabled={pending} style={styles.primaryBtn}>
          {connected ? "Add" : "Connect & add"}
        </button>
      </div>
      {shown !== null && (
        <div role="alert" style={{ ...styles.hint, ...styles.hintError, marginTop: 6 }}>
          {shown}
        </div>
      )}
    </form>
  );
}
