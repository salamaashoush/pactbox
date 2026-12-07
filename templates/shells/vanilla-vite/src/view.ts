import { type Todo, titleProblem } from "./todos.js";

export interface TodoHandlers {
  /** Resolves to whether the todo was added, so the field clears only then. */
  readonly add: (title: string) => Promise<boolean>;
  readonly toggle: (todo: Todo) => void;
  /** Resolves to whether the todo was renamed, so editing ends only then. */
  readonly rename: (todo: Todo, title: string) => Promise<boolean>;
  readonly remove: (todo: Todo) => void;
  readonly refresh: () => void;
}

export interface TodoState {
  readonly connected: boolean;
  readonly todos: readonly Todo[];
  readonly loading: boolean;
  readonly pending: boolean;
  readonly error: string | null;
  readonly status: { readonly tone: "info" | "ok" | "err"; readonly text: string } | null;
}

type Filter = "all" | "active" | "completed";

function element<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> = {},
  ...children: (Node | string)[]
): HTMLElementTagNameMap[K] {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
}

/** Draws the todo card into `root`; the returned function redraws it for a new state. */
export function mountTodoView(root: HTMLElement, handlers: TodoHandlers): (state: TodoState) => void {
  const heading = element("strong", { className: "card-title" });
  const refresh = element("button", { type: "button", className: "ghost", onclick: () => handlers.refresh() });
  const summaryText = element("div", { className: "muted" });
  const progressFill = element("div");
  progressFill.style.height = "100%";
  progressFill.style.borderRadius = "999px";
  progressFill.style.background = "linear-gradient(90deg, var(--dapp-accent, #2563eb), #22c55e)";
  progressFill.style.transition = "width 200ms ease";
  const progressTrack = element("div", {}, progressFill);
  progressTrack.style.width = "100%";
  progressTrack.style.height = "6px";
  progressTrack.style.borderRadius = "999px";
  progressTrack.style.background = "var(--dapp-border, #27272a)";
  progressTrack.style.overflow = "hidden";
  const summaryBox = element("div", { hidden: true }, summaryText, progressTrack);
  summaryBox.style.display = "flex";
  summaryBox.style.flexDirection = "column";
  summaryBox.style.gap = "6px";

  const input = element("input", { placeholder: "What needs doing?", ariaLabel: "New todo" });
  const submit = element("button", { type: "submit", className: "primary" });
  const problem = element("div", { className: "hint error", role: "alert", hidden: true });
  const form = element("form", { noValidate: true }, element("div", { className: "row" }, input, submit), problem);

  const filterBar = element("div", { className: "row" });
  filterBar.setAttribute("role", "tablist");
  filterBar.setAttribute("aria-label", "Filter todos");

  const body = element("div");
  const status = element("div", { role: "status", hidden: true });
  root.append(element("div", { className: "card-head" }, heading, refresh), summaryBox, form, filterBar, body, status);

  let state: TodoState | null = null;
  let activeFilter: Filter = "all";
  const editing = new Map<string, string>();

  function showProblem(text: string | null) {
    problem.hidden = text === null;
    problem.textContent = text ?? "";
    input.setAttribute("aria-invalid", String(text !== null));
  }

  input.addEventListener("input", () => {
    if (!problem.hidden) showProblem(titleProblem(input.value));
  });
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    const found = titleProblem(input.value);
    if (state?.connected === true) {
      showProblem(found);
      if (found !== null) return;
    }
    void handlers.add(input.value.trim()).then((added) => {
      if (added) input.value = "";
    });
  });

  function renderFilterTabs(total: number, activeCount: number, completedCount: number) {
    const defs: readonly { readonly id: Filter; readonly label: string }[] = [
      { id: "all", label: `All (${total})` },
      { id: "active", label: `Active (${activeCount})` },
      { id: "completed", label: `Completed (${completedCount})` },
    ];
    filterBar.replaceChildren(
      ...defs.map((def) => {
        const selected = activeFilter === def.id;
        const btn = element("button", {
          type: "button",
          className: selected ? "primary" : "ghost",
          textContent: def.label,
          onclick: () => {
            activeFilter = def.id;
            redraw();
          },
        });
        btn.setAttribute("role", "tab");
        btn.setAttribute("aria-selected", String(selected));
        return btn;
      }),
    );
  }

  function item(todo: Todo, pending: boolean): HTMLLIElement {
    const checkbox = element("input", {
      type: "checkbox",
      checked: todo.completed,
      disabled: pending,
      ariaLabel: todo.completed ? `Reopen ${todo.title}` : `Complete ${todo.title}`,
      onchange: () => handlers.toggle(todo),
    });
    const remove = element("button", {
      type: "button",
      className: "ghost danger",
      disabled: pending,
      textContent: "Remove",
      onclick: () => handlers.remove(todo),
    });
    const draft = editing.get(todo.id);
    if (draft === undefined) {
      const startEditing = () => {
        editing.set(todo.id, todo.title);
        redraw();
      };
      const title = element("span", {
        className: todo.completed ? "title done" : "title",
        title: "Double-click to rename",
        textContent: todo.title,
        ondblclick: startEditing,
      });
      const rename = element("button", {
        type: "button",
        className: "ghost",
        disabled: pending,
        textContent: "Rename",
        onclick: startEditing,
      });
      return element("li", { className: "item" }, checkbox, title, element("div", { className: "actions" }, rename, remove));
    }

    const field = element("input", { value: draft, ariaLabel: `Rename ${todo.title}`, className: "edit" });
    const save = element("button", { type: "button", className: "ghost", textContent: "Save", disabled: pending });
    const cancel = element("button", { type: "button", className: "ghost", textContent: "Cancel" });
    const check = () => {
      const found = titleProblem(field.value);
      field.setAttribute("aria-invalid", String(found !== null));
      field.title = found ?? "";
      save.disabled = pending || found !== null;
      return found === null;
    };
    const stop = () => {
      editing.delete(todo.id);
      redraw();
    };
    const commit = () => {
      if (!check()) return;
      const next = field.value.trim();
      if (next === todo.title) return stop();
      void handlers.rename(todo, next).then((renamed) => {
        if (renamed) stop();
      });
    };
    field.addEventListener("input", () => {
      editing.set(todo.id, field.value);
      check();
    });
    field.addEventListener("keydown", (e) => {
      if (e.key === "Enter") commit();
      if (e.key === "Escape") stop();
    });
    save.onclick = commit;
    cancel.onclick = stop;
    check();
    queueMicrotask(() => field.focus());
    return element("li", { className: "item" }, checkbox, field, element("div", { className: "actions" }, save, cancel, remove));
  }

  function redraw() {
    if (state === null) return;
    const { connected, todos, loading, pending, error } = state;
    const total = todos.length;
    const completed = todos.filter((todo) => todo.completed).length;
    const active = total - completed;
    const pct = total === 0 ? 0 : Math.round((completed / total) * 100);

    heading.textContent = connected ? `Your todos · ${active} open of ${total}` : "Your todos";
    refresh.textContent = loading ? "Reading…" : "Refresh";
    refresh.disabled = !connected || loading;
    submit.textContent = connected ? "Add" : "Connect & add";
    submit.disabled = pending;

    summaryBox.hidden = !connected || total === 0;
    summaryText.textContent = `${completed} of ${total} completed (${pct}%)`;
    progressFill.style.width = `${pct}%`;

    filterBar.hidden = !connected;
    if (connected) {
      renderFilterTabs(total, active, completed);
    }

    const visible = todos.filter((todo) => {
      if (activeFilter === "active") return !todo.completed;
      if (activeFilter === "completed") return todo.completed;
      return true;
    });

    if (!connected) {
      body.replaceChildren(element("p", { className: "muted", textContent: "Connect a wallet to see and change its todos." }));
    } else if (error !== null) {
      body.replaceChildren(element("p", { className: "muted error", textContent: error }));
    } else if (total === 0) {
      const text = loading ? "Reading your todos…" : "Nothing to do yet. Add a todo above.";
      body.replaceChildren(element("p", { className: "muted", textContent: text }));
    } else if (visible.length === 0) {
      body.replaceChildren(element("p", { className: "muted", textContent: "No todos in this view." }));
    } else {
      body.replaceChildren(element("ul", { className: "list" }, ...visible.map((todo) => item(todo, pending))));
    }

    status.hidden = state.status === null;
    status.className = `status ${state.status?.tone ?? ""}`;
    status.textContent = state.status?.text ?? "";
  }

  return (next) => {
    state = next;
    redraw();
  };
}
