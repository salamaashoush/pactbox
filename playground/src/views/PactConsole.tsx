import { For } from "@barqjs/core";
import { Repl, type ReplHandle, type ReplOutput } from "@barqjs/arc-workbench";

import { shell } from "../shell.ts";

export interface PactConsoleProps {
  /** Active workspace entry `.repl` file (e.g. `token.repl`), used for quick starter chips. */
  entryFile?: string;
  /** Evaluates a Pact expression or `:meta` command. */
  onSubmit: (code: string, signal: AbortSignal) => Promise<ReplOutput[]>;
  /** Receives the imperative `ReplHandle` once mounted. */
  handle?: (handle: ReplHandle) => void;
}

/**
 * Pact-aware input completeness check: ignores `;` line comments, treats
 * `"..."` as strings with `\"` escapes, and leaves single-quoted Pact symbols
 * (like `'alice` or `'free.token`) untouched so they never block submission.
 */
export function isPactComplete(text: string): boolean {
  const trimmed = text.trim();
  if (trimmed === "" || trimmed.startsWith(":")) return true;

  const stack: string[] = [];
  let inString = false;
  let inComment = false;

  for (let i = 0; i < text.length; i++) {
    const ch = text[i]!;
    if (inComment) {
      if (ch === "\n") inComment = false;
      continue;
    }
    if (inString) {
      if (ch === "\\") {
        i++;
      } else if (ch === '"') {
        inString = false;
      }
      continue;
    }
    if (ch === ";") {
      inComment = true;
    } else if (ch === '"') {
      inString = true;
    } else if (ch === "(") {
      stack.push(")");
    } else if (ch === "[") {
      stack.push("]");
    } else if (ch === "{") {
      stack.push("}");
    } else if (ch === ")" || ch === "]" || ch === "}") {
      if (stack.at(-1) === ch) stack.pop();
      else return true;
    }
  }
  return !inString && stack.length === 0;
}

/**
 * Converts Markdown builtin docs into compact, scannable plain text for the
 * monospaced console transcript (strips fences, table separator rows, and
 * heading hashes while keeping code examples indented).
 */
export function formatDocForConsole(markdown: string): string {
  const lines = markdown.trim().split("\n");
  const out: string[] = [];
  let inCode = false;

  for (const raw of lines) {
    const trimmed = raw.trim();
    if (trimmed.startsWith("```")) {
      inCode = !inCode;
      continue;
    }
    if (inCode) {
      out.push(`  ${raw}`);
      continue;
    }
    if (/^\|[\s:|-]+\|$/.test(trimmed)) {
      continue;
    }
    if (trimmed.startsWith("|") && trimmed.endsWith("|")) {
      const cells = trimmed
        .slice(1, -1)
        .split("|")
        .map((cell) => cell.trim().replaceAll("`", ""));
      out.push(`  ${cells.join(" — ")}`);
      continue;
    }
    const heading = /^#{1,6}\s+(.*)$/.exec(trimmed);
    if (heading) {
      out.push(heading[1]!.toUpperCase());
      continue;
    }
    out.push(raw.replaceAll("`", ""));
  }

  return out
    .join("\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

/**
 * Interactive Pact 5 REPL console built on `@barqjs/arc-workbench`'s `<Repl />`
 * with Pact-aware delimiter balancing, clickable starter expressions, and
 * integrated toolbar-free workbench chrome.
 */
export function PactConsole(props: PactConsoleProps) {
  let inner: ReplHandle | undefined;

  const starters = () => [
    "(map (+ 1) [1 2 3])",
    '(format "Hello, {}!" ["Pact 5"])',
    "(env-chain-data)",
    ...(props.entryFile ? [`:load ${props.entryFile}`] : []),
    ":doc with-read",
    ":help",
  ];

  return (
    <Repl
      aria-label="Pact REPL"
      toolbar={false}
      fill
      flush
      prompt="pact>"
      continuationPrompt="...  "
      isComplete={isPactComplete}
      storageKey="pact-playground-repl"
      inputPlaceholder="Evaluate a Pact expression or type :help…"
      inputHint="↵ Run · ⇧↵ Line · ↑↓ History"
      empty={
        <div class={shell.consoleEmpty}>
          <div class={shell.consoleHero}>
            <span class={shell.consoleBadge} aria-hidden="true">
              λ
            </span>
            <div>
              <div class={shell.consoleHeading}>Pact 5 Interactive Console</div>
              <div class={shell.consoleSub}>
                Evaluates against what the last script left in the session. Try an expression or{" "}
                <code>:help</code> for REPL commands.
              </div>
            </div>
          </div>
          <div class={shell.consoleChips} role="group" aria-label="Starter expressions">
            <For each={starters()}>
              {(expr) => (
                <button
                  type="button"
                  class={shell.consoleChip}
                  onClick={() => inner?.run(expr)}
                >
                  <span class={shell.consoleChipPrompt} aria-hidden="true">
                    ›
                  </span>
                  <span>{expr}</span>
                </button>
              )}
            </For>
          </div>
        </div>
      }
      handle={(given) => {
        inner = given;
        props.handle?.(given);
      }}
      onSubmit={props.onSubmit}
    />
  );
}
