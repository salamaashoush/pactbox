import { For, Show, createEffect, createMemo, createSignal } from "@barqjs/core";
import { ansi } from "@barqjs/arc-terminal";
import { Repl, type ReplCaret, type ReplHandle, type ReplInputField, type ReplOutput } from "@barqjs/arc-workbench";

import { shell } from "../shell.ts";

export interface PactCompletionItem {
  readonly label: string;
  readonly insertText?: string;
  readonly kind: "command" | "builtin" | "keyword" | "module" | "function" | "file";
  readonly detail?: string;
  readonly doc?: string;
}

export interface PactConsoleProps {
  /** Active workspace entry `.repl` file (e.g. `token.repl`), used for quick starter chips. */
  entryFile?: string;
  /** Workspace file paths for `:load` completion. */
  files?: readonly string[];
  /** All Pact 5 `[name, category]` pairs from `session.call("builtinPages", [])`. */
  builtins?: readonly (readonly [string, string])[];
  /** Deployed module names on the active chain. */
  modules?: readonly string[];
  /** Lazily resolves full Markdown documentation for a Pact 5 builtin. */
  resolveBuiltinDoc?: (name: string) => Promise<string | null>;
  /** Lazily resolves exported members for a deployed module (`moduleName.`). */
  resolveModuleMembers?: (moduleName: string) => Promise<readonly PactCompletionItem[]>;
  /** Evaluates a Pact expression or `:meta` command. */
  onSubmit: (code: string, signal: AbortSignal) => Promise<ReplOutput[]>;
  /** Receives the imperative `ReplHandle` once mounted. */
  handle?: (handle: ReplHandle) => void;
}

export interface ReplCommandSpec {
  readonly name: string;
  readonly usage: string;
  readonly summary: string;
  readonly doc: string;
}

export const REPL_COMMANDS: readonly ReplCommandSpec[] = [
  {
    name: ":help",
    usage: ":help [commands|repl|shortcuts|examples]",
    summary: "Show REPL commands, builtins, and shortcuts",
    doc: "Show the interactive Pact 5 REPL guide.\nTopics:\n  :help commands   Console :commands\n  :help repl       Transaction & env-* builtins\n  :help shortcuts  Keyboard & autocomplete keys\n  :help examples   Copy-ready Pact 5 snippets",
  },
  {
    name: ":doc",
    usage: ":doc <builtin>",
    summary: "Show documentation for a Pact 5 builtin",
    doc: "Display the signature, description, and examples for any Pact 5 builtin or REPL function.\nExample:\n  :doc with-read\n  :doc env-sigs",
  },
  {
    name: ":builtins",
    usage: ":builtins [filter]",
    summary: "Search or list Pact 5 builtins",
    doc: "List Pact 5 builtins, optionally filtered by substring.\nExamples:\n  :builtins env-\n  :builtins with-\n  :builtins keyset",
  },
  {
    name: ":load",
    usage: ":load [file]",
    summary: "Load and run a .repl or .pact workspace file",
    doc: "Run a workspace .repl or .pact file inside the live REPL session.\nWithout an argument, loads the active entry file.",
  },
  {
    name: ":modules",
    usage: ":modules",
    summary: "List deployed modules on the active chain",
    doc: "List all modules currently deployed on the selected chain (including coin, ns, and your deployed contracts).",
  },
  {
    name: ":describe",
    usage: ":describe <module>",
    summary: "Inspect a deployed module's functions and tables",
    doc: "Show the exported functions, capabilities, schemas, and tables of a deployed module.\nExample:\n  :describe coin",
  },
  {
    name: ":accounts",
    usage: ":accounts",
    summary: "Show funded dev accounts and active signer",
    doc: "List development accounts on the active network along with their account names and public keys.",
  },
  {
    name: ":env",
    usage: ":env",
    summary: "Show active network, chain, signer, and files",
    doc: "Display the current Playground network, chain ID, active signer, and workspace files.",
  },
  {
    name: ":reset",
    usage: ":reset",
    summary: "Reset the in-browser REPL session state",
    doc: "Clear REPL bindings, loaded definitions, and transaction state to start fresh.",
  },
  {
    name: ":clear",
    usage: ":clear",
    summary: "Clear REPL transcript (Ctrl+L)",
    doc: "Clear the visible console output while keeping your REPL session state intact.",
  },
];

const HELP_TOPICS: readonly PactCompletionItem[] = [
  { label: "commands", kind: "command", detail: "All :commands", doc: "List every REPL meta-command (:load, :doc, :builtins, :modules, :describe, :accounts, :env, :reset, :clear)." },
  { label: "repl", kind: "command", detail: "REPL builtins", doc: "Essential Pact REPL functions: begin-tx, commit-tx, rollback-tx, env-data, env-keys, env-sigs, expect." },
  { label: "shortcuts", kind: "command", detail: "Keyboard keys", doc: "Autocomplete, multiline editing, history recall, and clear shortcuts." },
  { label: "examples", kind: "command", detail: "Runnable snippets", doc: "Quick Pact 5 expressions to copy or try immediately." },
];

const PACT_KEYWORDS: readonly { name: string; detail: string; doc: string }[] = [
  { name: "defun", detail: "Define function", doc: "(defun name:type (arg:type) body...)" },
  { name: "defcap", detail: "Define capability", doc: "(defcap NAME:bool (arg:type) @managed ... body)" },
  { name: "defconst", detail: "Define constant", doc: "(defconst NAME:type value)" },
  { name: "defschema", detail: "Define table schema", doc: "(defschema name field:type ...)" },
  { name: "deftable", detail: "Define table", doc: "(deftable name:{schema})" },
  { name: "defpact", detail: "Define multi-step pact", doc: "(defpact name (args) (step ...) (step ...))" },
  { name: "module", detail: "Define module", doc: "(module name governance body...)" },
  { name: "interface", detail: "Define interface", doc: "(interface name body...)" },
  { name: "let", detail: "Local bindings", doc: "(let ((x 1) (y 2)) (+ x y))" },
  { name: "let*", detail: "Sequential local bindings", doc: "(let* ((x 1) (y (+ x 1))) y)" },
  { name: "lambda", detail: "Anonymous function", doc: "(lambda (x) (+ x 1))" },
  { name: "if", detail: "Conditional branch", doc: "(if cond then-expr else-expr)" },
  { name: "cond", detail: "Multi-branch conditional", doc: "(cond (test1 expr1) (test2 expr2) default)" },
  { name: "and", detail: "Logical AND", doc: "(and expr1 expr2)" },
  { name: "or", detail: "Logical OR", doc: "(or expr1 expr2)" },
  { name: "enforce", detail: "Assert condition", doc: "(enforce condition \"error message\")" },
  { name: "enforce-one", detail: "Assert at least one", doc: "(enforce-one \"msg\" [(enforce ...)])" },
  { name: "try", detail: "Fallback on error", doc: "(try default-expr expr)" },
  { name: "with-capability", detail: "Acquire capability", doc: "(with-capability (CAP args) body...)" },
  { name: "use", detail: "Import module", doc: "(use module-name)" },
  { name: "namespace", detail: "Enter namespace", doc: "(namespace \"free\")" },
  { name: "step", detail: "Defpact step", doc: "(step expr)" },
  { name: "step-with-rollback", detail: "Defpact step + rollback", doc: "(step-with-rollback expr rollback-expr)" },
  { name: "yield", detail: "Yield cross-chain data", doc: "(yield { \"key\": val } target-chain)" },
  { name: "resume", detail: "Resume yielded data", doc: "(resume { \"key\" := val } body)" },
];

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

/** Extracts a concise one-line summary from a builtin's Markdown doc page. */
export function summarizeBuiltinDoc(markdown: string): string {
  for (const raw of markdown.split("\n")) {
    const line = raw.trim();
    if (!line || line.startsWith("#") || line.startsWith("```") || line.startsWith("|")) continue;
    const clean = line.replaceAll("`", "").replaceAll("**", "").trim();
    if (clean) return clean.length > 72 ? `${clean.slice(0, 69)}…` : clean;
  }
  return "Pact 5 builtin";
}

/**
 * Converts Markdown builtin docs into scannable ANSI-styled text for the
 * monospaced console transcript (highlights headings, signatures, and examples).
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
      out.push(`  ${ansi.cyan(raw)}`);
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
      out.push(`  ${ansi.yellow(cells[0] ?? "")}${cells.length > 1 ? ` — ${cells.slice(1).join(" — ")}` : ""}`);
      continue;
    }
    const heading = /^#{1,6}\s+(.*)$/.exec(trimmed);
    if (heading) {
      out.push(ansi.bold(ansi.cyan(heading[1]!.toUpperCase())));
      continue;
    }
    out.push(raw.replaceAll("`", ""));
  }

  return out
    .join("\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

/** Plain-text compact preview for the inline autocomplete documentation pane. */
function formatDocForPopup(markdown: string): string {
  const lines = markdown.trim().split("\n");
  const out: string[] = [];
  let inCode = false;
  for (const raw of lines) {
    const trimmed = raw.trim();
    if (trimmed.startsWith("```")) {
      inCode = !inCode;
      continue;
    }
    if (/^\|[\s:|-]+\|$/.test(trimmed)) continue;
    if (trimmed.startsWith("#")) continue;
    if (inCode) {
      out.push(`  ${raw}`);
      continue;
    }
    if (trimmed.startsWith("|") && trimmed.endsWith("|")) {
      const cells = trimmed
        .slice(1, -1)
        .split("|")
        .map((c) => c.trim().replaceAll("`", ""));
      out.push(`  ${cells.join(" — ")}`);
      continue;
    }
    out.push(raw.replaceAll("`", "").replaceAll("**", ""));
  }
  return out
    .join("\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim()
    .slice(0, 650);
}

/** Rich ANSI-formatted `:help` output with topic drill-down. */
export function formatHelpForConsole(rawTopic?: string): string {
  const topic = (rawTopic ?? "").trim().toLowerCase();

  const commandsBlock = [
    ansi.bold(ansi.cyan("COMMANDS")),
    ...REPL_COMMANDS.map((c) => `  ${ansi.green(c.usage.padEnd(28))} ${c.summary}`),
  ].join("\n");

  const replBuiltinsBlock = [
    ansi.bold(ansi.cyan("ESSENTIAL REPL BUILTINS")),
    `  ${ansi.yellow("(begin-tx \"name\")".padEnd(28))} Start a new REPL transaction`,
    `  ${ansi.yellow("(commit-tx)".padEnd(28))} Commit the current transaction`,
    `  ${ansi.yellow("(rollback-tx)".padEnd(28))} Roll back the current transaction`,
    `  ${ansi.yellow("(env-data { \"k\": v })".padEnd(28))} Set transaction JSON data`,
    `  ${ansi.yellow("(env-keys [\"pubkey\"])".padEnd(28))} Set signing keys for the tx`,
    `  ${ansi.yellow("(env-sigs [{ \"key\": k, \"caps\": [...] }])".padEnd(28))} Attach scoped capabilities`,
    `  ${ansi.yellow("(env-chain-data { \"chain-id\": \"0\" })".padEnd(28))} Inspect or set chain metadata`,
    `  ${ansi.yellow("(expect \"msg\" expected expr)".padEnd(28))} Assert expression equals value`,
    `  ${ansi.yellow("(expect-failure \"msg\" expr)".padEnd(28))} Assert expression fails`,
  ].join("\n");

  const shortcutsBlock = [
    ansi.bold(ansi.cyan("KEYBOARD & AUTOCOMPLETE")),
    `  ${ansi.green("Tab / Ctrl+Space".padEnd(22))} Open or accept autocomplete suggestion`,
    `  ${ansi.green("↑ / ↓".padEnd(22))} Navigate suggestions (or command history)`,
    `  ${ansi.green("Enter".padEnd(22))} Run expression (or accept partial completion)`,
    `  ${ansi.green("Shift+Enter".padEnd(22))} Insert newline without evaluating`,
    `  ${ansi.green("Esc".padEnd(22))} Dismiss autocomplete popup`,
    `  ${ansi.green("Ctrl+L".padEnd(22))} Clear transcript`,
    `  ${ansi.green("Ctrl+C".padEnd(22))} Cancel running evaluation`,
  ].join("\n");

  const examplesBlock = [
    ansi.bold(ansi.cyan("EXAMPLES")),
    `  ${ansi.cyan("(map (+ 1) [1 2 3])")}`,
    `  ${ansi.cyan('(format "Hello, {}!" ["Pact 5"])')}`,
    `  ${ansi.cyan('(let ((a 10) (b 32)) (+ a b))')}`,
    `  ${ansi.cyan("(env-chain-data)")}`,
    `  ${ansi.cyan(":doc with-read")}`,
    `  ${ansi.cyan(":builtins env-")}`,
    `  ${ansi.cyan(":describe coin")}`,
  ].join("\n");

  if (topic === "commands" || topic === "cmd") return commandsBlock;
  if (topic === "repl" || topic === "builtins" || topic === "tx") return replBuiltinsBlock;
  if (topic === "shortcuts" || topic === "keys") return shortcutsBlock;
  if (topic === "examples" || topic === "ex") return examplesBlock;

  return [
    `${ansi.bold("Pact 5 Interactive REPL")} ${ansi.dim("— type Tab or Ctrl+Space anytime for autocomplete")}`,
    "",
    commandsBlock,
    "",
    replBuiltinsBlock,
    "",
    shortcutsBlock,
    "",
    ansi.dim("Tip: run :help examples, :builtins <filter>, or :doc <name> for detailed builtin docs."),
  ].join("\n");
}

interface TokenContext {
  readonly mode: "command" | "load-file" | "doc-builtin" | "describe-module" | "help-topic" | "member" | "expr";
  readonly start: number;
  readonly end: number;
  readonly query: string;
  readonly moduleName?: string;
}

/** Checks whether the caret sits inside a Pact string literal or `;` comment. */
function isInStringOrComment(text: string, caret: number): boolean {
  let inString = false;
  let inComment = false;
  for (let i = 0; i < caret && i < text.length; i++) {
    const ch = text[i]!;
    if (inComment) {
      if (ch === "\n") inComment = false;
      continue;
    }
    if (inString) {
      if (ch === "\\") i++;
      else if (ch === '"') inString = false;
      continue;
    }
    if (ch === ";") inComment = true;
    else if (ch === '"') inString = true;
  }
  return inString || inComment;
}

const TOKEN_CHAR = /[A-Za-z0-9%#+\-_&$@<>=^?*!|/~.:]/;

function extractTokenContext(text: string, caret: number): TokenContext | null {
  if (isInStringOrComment(text, caret)) return null;
  const before = text.slice(0, caret);

  // Meta commands at start of input (single-line only).
  if (!before.includes("\n")) {
    const leading = /^\s*(:[a-zA-Z-]*)$/.exec(before);
    if (leading) {
      const tok = leading[1]!;
      return { mode: "command", start: caret - tok.length, end: caret, query: tok };
    }
    const loadMatch = /^\s*:load\s+([^\s]*)$/.exec(before);
    if (loadMatch) {
      const arg = loadMatch[1]!;
      return { mode: "load-file", start: caret - arg.length, end: caret, query: arg };
    }
    const docMatch = /^\s*:(?:doc|builtins)\s+([^\s]*)$/.exec(before);
    if (docMatch) {
      const arg = docMatch[1]!;
      return { mode: "doc-builtin", start: caret - arg.length, end: caret, query: arg };
    }
    const descMatch = /^\s*:describe\s+([^\s]*)$/.exec(before);
    if (descMatch) {
      const arg = descMatch[1]!;
      return { mode: "describe-module", start: caret - arg.length, end: caret, query: arg };
    }
    const helpMatch = /^\s*:help\s+([^\s]*)$/.exec(before);
    if (helpMatch) {
      const arg = helpMatch[1]!;
      return { mode: "help-topic", start: caret - arg.length, end: caret, query: arg };
    }
  }

  let start = caret;
  while (start > 0 && TOKEN_CHAR.test(before[start - 1]!)) {
    start--;
  }
  const token = before.slice(start, caret);

  // Qualified module member access: e.g. `coin.get-` or `free.token.transfer`
  const lastDot = token.lastIndexOf(".");
  if (lastDot > 0) {
    const modName = token.slice(0, lastDot);
    const memberPrefix = token.slice(lastDot + 1);
    return {
      mode: "member",
      start: start + lastDot + 1,
      end: caret,
      query: memberPrefix,
      moduleName: modName,
    };
  }

  return { mode: "expr", start, end: caret, query: token };
}

function rankMatch(label: string, query: string): number {
  if (!query) return 50;
  const low = label.toLowerCase();
  const q = query.toLowerCase();
  if (low === q) return 1000;
  if (low.startsWith(q)) return 500 - (low.length - q.length);
  const segIdx = low.indexOf(`-${q}`);
  if (segIdx !== -1) return 300 - segIdx;
  const subIdx = low.indexOf(q);
  if (subIdx !== -1) return 200 - subIdx;
  // Subsequence fuzzy match
  let qi = 0;
  for (let i = 0; i < low.length && qi < q.length; i++) {
    if (low[i] === q[qi]) qi++;
  }
  if (qi === q.length) return 100 - (low.length - q.length);
  return -1;
}

function badgeGlyph(kind: PactCompletionItem["kind"]): string {
  switch (kind) {
    case "command":
      return ":";
    case "builtin":
      return "λ";
    case "keyword":
      return "kw";
    case "module":
      return "M";
    case "function":
      return "fn";
    case "file":
      return "f";
  }
}

const CLOSE_PAIR: Readonly<Record<string, string>> = {
  "(": ")",
  "[": "]",
  "{": "}",
  '"': '"',
};

function caretOf(el: HTMLTextAreaElement): ReplCaret {
  const pos = el.selectionStart ?? el.value.length;
  const val = el.value;
  return {
    onFirstLine: !val.slice(0, pos).includes("\n"),
    onLastLine: !val.slice(pos).includes("\n"),
  };
}

/**
 * Interactive Pact 5 REPL console built on `@barqjs/arc-workbench`'s `<Repl />`
 * with live Pact 5 autocomplete (builtins, `:commands`, workspace files, and
 * deployed module members), inline documentation preview, auto-closing
 * delimiters, and clickable starter expressions.
 */
export function PactConsole(props: PactConsoleProps) {
  let inner: ReplHandle | undefined;
  let textareaEl: HTMLTextAreaElement | undefined;
  const memberCache = new Map<string, readonly PactCompletionItem[]>();
  const docCache = new Map<string, string>();

  const [caretPos, setCaretPos] = createSignal(0);
  const [menuOpen, setMenuOpen] = createSignal(false);
  const [explicitTrigger, setExplicitTrigger] = createSignal(false);
  const [selectedIdx, setSelectedIdx] = createSignal(0);
  const [memberTick, setMemberTick] = createSignal(0);
  const [docTick, setDocTick] = createSignal(0);
  const [popupPos, setPopupPos] = createSignal<{ left: number; bottom: number; maxHeight: number }>({
    left: 16,
    bottom: 56,
    maxHeight: 240,
  });

  function updatePopupPos(): void {
    if (!textareaEl || typeof window === "undefined") return;
    const rect = textareaEl.getBoundingClientRect();
    const bottom = Math.max(24, window.innerHeight - rect.top + 8);
    const maxW = Math.min(704, window.innerWidth - 32);
    const left = Math.max(12, Math.min(rect.left - 8, window.innerWidth - maxW - 12));
    const maxHeight = Math.max(120, Math.min(260, rect.top - 20));
    setPopupPos({ left, bottom, maxHeight });
  }

  // Clear cached module member completions whenever the deployed module list changes.
  createEffect(
    () => props.modules,
    () => {
      memberCache.clear();
      setMemberTick((t) => t + 1);
    },
  );

  const builtinNameSet = createMemo(() => new Set((props.builtins ?? []).map(([name]) => name)));

  const builtinItems = createMemo<readonly PactCompletionItem[]>(() =>
    (props.builtins ?? []).map(([name, category]) => ({
      label: name,
      kind: "builtin" as const,
      detail: category || "Builtin",
    })),
  );

  const keywordItems = createMemo<readonly PactCompletionItem[]>(() =>
    PACT_KEYWORDS.filter((kw) => !builtinNameSet().has(kw.name)).map((kw) => ({
      label: kw.name,
      kind: "keyword" as const,
      detail: kw.detail,
      doc: kw.doc,
    })),
  );

  const commandItems: readonly PactCompletionItem[] = REPL_COMMANDS.map((cmd) => ({
    label: cmd.name,
    insertText:
      cmd.name === ":load" || cmd.name === ":doc" || cmd.name === ":describe" || cmd.name === ":builtins"
        ? `${cmd.name} `
        : cmd.name,
    kind: "command",
    detail: cmd.summary,
    doc: cmd.doc,
  }));

  const starters = () => [
    "(map (+ 1) [1 2 3])",
    '(format "Hello, {}!" ["Pact 5"])',
    "(env-chain-data)",
    ...(props.entryFile ? [`:load ${props.entryFile}`] : []),
    ":modules",
    ":builtins env-",
    ":doc with-read",
    ":help",
  ];

  function ensureModuleMembers(modName: string): void {
    if (memberCache.has(modName) || !props.resolveModuleMembers) return;
    memberCache.set(modName, []);
    void props
      .resolveModuleMembers(modName)
      .then((items) => {
        memberCache.set(modName, items);
        setMemberTick((t) => t + 1);
      })
      .catch(() => {
        memberCache.delete(modName);
      });
  }

  function renderInput(field: ReplInputField) {
    const context = createMemo(() => extractTokenContext(field.value(), caretPos()));

    const items = createMemo<readonly PactCompletionItem[]>(() => {
      void memberTick();
      const ctx = context();
      if (!ctx) return [];

      let pool: readonly PactCompletionItem[] = [];
      if (ctx.mode === "command") {
        pool = commandItems;
      } else if (ctx.mode === "load-file") {
        const files = [...(props.files ?? [])]
          .filter((f) => f.endsWith(".repl") || f.endsWith(".pact"))
          .sort((a, b) => {
            const aRepl = a.endsWith(".repl") ? 0 : 1;
            const bRepl = b.endsWith(".repl") ? 0 : 1;
            return aRepl - bRepl || a.localeCompare(b);
          });
        pool = files.map((f) => ({
          label: f,
          kind: "file" as const,
          detail: f.endsWith(".repl") ? "REPL script" : "Pact module",
          doc: `Load and evaluate ${f} in the current REPL session.`,
        }));
      } else if (ctx.mode === "doc-builtin") {
        pool = builtinItems();
      } else if (ctx.mode === "describe-module") {
        pool = (props.modules ?? []).map((m) => ({
          label: m,
          kind: "module" as const,
          detail: "Deployed module",
          doc: `Inspect exported functions, capabilities, schemas, and tables of ${m}.`,
        }));
      } else if (ctx.mode === "help-topic") {
        pool = HELP_TOPICS;
      } else if (ctx.mode === "member" && ctx.moduleName) {
        ensureModuleMembers(ctx.moduleName);
        pool = memberCache.get(ctx.moduleName) ?? [];
      } else {
        // Expression completion: require at least 1 char unless triggered explicitly via Tab/Ctrl+Space.
        if (!ctx.query && !explicitTrigger()) return [];
        const mods: PactCompletionItem[] = (props.modules ?? []).map((m) => ({
          label: m,
          insertText: `${m}.`,
          kind: "module",
          detail: "Deployed module",
          doc: `Deployed module on active chain. Type ${m}. to browse its functions.`,
        }));
        pool = [...mods, ...keywordItems(), ...builtinItems()];
      }

      const scored = pool
        .map((item) => ({ item, score: rankMatch(item.label, ctx.query) }))
        .filter((entry) => entry.score >= 0)
        .sort((a, b) => b.score - a.score || a.item.label.localeCompare(b.item.label))
        .slice(0, 30)
        .map((entry) => entry.item);

      // Don't keep popup open on an exact finished command when not explicitly opened.
      if (
        !explicitTrigger() &&
        ctx.mode === "command" &&
        scored.length === 1 &&
        scored[0]!.label === ctx.query &&
        (scored[0]!.insertText ?? scored[0]!.label) === ctx.query
      ) {
        return [];
      }
      return scored;
    });

    const visible = createMemo(() => menuOpen() && items().length > 0 && !field.running());

    createEffect(
      () => items().length,
      (len) => {
        setSelectedIdx((prev) => (len === 0 || prev >= len ? 0 : prev));
      },
    );

    const activeItem = createMemo(() => items()[selectedIdx()] ?? items()[0]);

    createEffect(
      () => [visible(), activeItem()?.label, activeItem()?.kind] as const,
      ([isVis, name, kind]) => {
        if (!isVis) return;
        updatePopupPos();
        if (kind === "builtin" && name && !docCache.has(name) && props.resolveBuiltinDoc) {
          docCache.set(name, "");
          void props
            .resolveBuiltinDoc(name)
            .then((md) => {
              docCache.set(name, md ? formatDocForPopup(md) : "");
              setDocTick((t) => t + 1);
            })
            .catch(() => {
              docCache.delete(name);
            });
        }
      },
    );

    const activeDoc = createMemo(() => {
      void docTick();
      const item = activeItem();
      if (!item) return undefined;
      if (item.doc) return item.doc;
      if (item.kind === "builtin") {
        const cached = docCache.get(item.label);
        return cached || undefined;
      }
      return undefined;
    });

    function syncTextareaHeight(): void {
      if (!textareaEl) return;
      textareaEl.style.height = "auto";
      textareaEl.style.height = `${Math.min(textareaEl.scrollHeight, 140)}px`;
    }

    createEffect(
      () => field.value(),
      (val) => {
        if (textareaEl && textareaEl.value !== val) {
          textareaEl.value = val;
        }
        queueMicrotask(syncTextareaHeight);
      },
    );

    function applyCompletion(item: PactCompletionItem): void {
      const ctx = context();
      if (!ctx || !textareaEl) return;
      const val = field.value();
      const inserted = item.insertText ?? item.label;
      const nextVal = `${val.slice(0, ctx.start)}${inserted}${val.slice(ctx.end)}`;
      const nextCaret = ctx.start + inserted.length;
      field.setValue(nextVal);
      textareaEl.value = nextVal;
      textareaEl.focus();
      textareaEl.setSelectionRange(nextCaret, nextCaret);
      setCaretPos(nextCaret);
      setSelectedIdx(0);
      // Keep menu open seamlessly when accepting `:load `, `:doc `, `:describe `, or `module.`.
      const keepOpen = inserted.endsWith(" ") || inserted.endsWith(".");
      setExplicitTrigger(keepOpen);
      setMenuOpen(keepOpen);
      queueMicrotask(syncTextareaHeight);
    }

    function handleKeyDown(event: KeyboardEvent): void {
      const el = event.currentTarget as HTMLTextAreaElement;
      const pos = el.selectionStart ?? el.value.length;
      const endPos = el.selectionEnd ?? pos;
      setCaretPos(pos);

      // Ctrl+Space opens autocomplete anywhere.
      if (event.ctrlKey && event.code === "Space") {
        event.preventDefault();
        setExplicitTrigger(true);
        setMenuOpen(true);
        setSelectedIdx(0);
        return;
      }

      if (visible()) {
        const list = items();
        if (event.key === "ArrowDown") {
          event.preventDefault();
          setSelectedIdx((i) => (i + 1) % list.length);
          return;
        }
        if (event.key === "ArrowUp") {
          event.preventDefault();
          setSelectedIdx((i) => (i - 1 + list.length) % list.length);
          return;
        }
        if (event.key === "Escape") {
          event.preventDefault();
          setMenuOpen(false);
          setExplicitTrigger(false);
          return;
        }
        if (event.key === "Tab") {
          event.preventDefault();
          const chosen = activeItem();
          if (chosen) applyCompletion(chosen);
          return;
        }
        if (event.key === "Enter" && !event.shiftKey) {
          const ctx = context();
          const chosen = activeItem();
          // Accept completion on Enter only if the user hasn't already typed it in full.
          if (chosen && ctx && (chosen.insertText ?? chosen.label) !== ctx.query) {
            event.preventDefault();
            applyCompletion(chosen);
            return;
          }
          setMenuOpen(false);
          setExplicitTrigger(false);
        }
      } else if (event.key === "Tab") {
        event.preventDefault();
        setExplicitTrigger(true);
        setMenuOpen(true);
        setSelectedIdx(0);
        // If there is exactly one match right away, complete it on the single Tab press.
        const list = items();
        if (list.length === 1) {
          applyCompletion(list[0]!);
        }
        return;
      }

      // Auto-close matching delimiters `(`, `[`, `{`, `"` and skip over closing chars.
      if (!event.ctrlKey && !event.metaKey && !event.altKey && pos === endPos) {
        const val = el.value;
        const nextChar = val[pos] ?? "";
        if ((event.key === ")" || event.key === "]" || event.key === "}" || event.key === '"') && nextChar === event.key) {
          event.preventDefault();
          el.setSelectionRange(pos + 1, pos + 1);
          setCaretPos(pos + 1);
          return;
        }
        const close = CLOSE_PAIR[event.key];
        if (close && (!nextChar || /[\s)\]}]/.test(nextChar))) {
          event.preventDefault();
          const nextVal = `${val.slice(0, pos)}${event.key}${close}${val.slice(pos)}`;
          field.setValue(nextVal);
          el.value = nextVal;
          el.setSelectionRange(pos + 1, pos + 1);
          setCaretPos(pos + 1);
          setMenuOpen(event.key === "(");
          setExplicitTrigger(event.key === "(");
          setSelectedIdx(0);
          queueMicrotask(syncTextareaHeight);
          return;
        }
        if (event.key === "Backspace" && pos > 0) {
          const prevChar = val[pos - 1]!;
          if (CLOSE_PAIR[prevChar] === nextChar) {
            event.preventDefault();
            const nextVal = `${val.slice(0, pos - 1)}${val.slice(pos + 1)}`;
            field.setValue(nextVal);
            el.value = nextVal;
            el.setSelectionRange(pos - 1, pos - 1);
            setCaretPos(pos - 1);
            queueMicrotask(syncTextareaHeight);
            return;
          }
        }
      }

      const handled = field.keyDown(event, caretOf(el));
      if (handled) {
        setMenuOpen(false);
        setExplicitTrigger(false);
      }
    }

    return (
      <div class={shell.replInputWrap}>
        <Show when={visible()}>
          <div
            class={shell.replPopup}
            role="listbox"
            aria-label="Pact REPL suggestions"
            style={{
              left: `${String(popupPos().left)}px`,
              bottom: `${String(popupPos().bottom)}px`,
              "max-height": `${String(popupPos().maxHeight)}px`,
            }}
          >
            <div class={activeDoc() ? shell.replPopupBody : shell.replPopupBodySingle}>
              <div class={shell.replPopupList}>
                <For each={items()}>
                  {(item, idx) => (
                    <button
                      type="button"
                      role="option"
                      aria-selected={idx() === selectedIdx()}
                      class={
                        idx() === selectedIdx()
                          ? `${shell.replPopupItem} ${shell.replPopupItemActive}`
                          : shell.replPopupItem
                      }
                      onMouseEnter={() => setSelectedIdx(idx())}
                      onMouseDown={(e) => {
                        e.preventDefault();
                        applyCompletion(item);
                      }}
                    >
                      <span class={shell.replPopupBadge} data-kind={item.kind} aria-hidden="true">
                        {badgeGlyph(item.kind)}
                      </span>
                      <span class={shell.replPopupLabel}>{item.label}</span>
                      <Show when={item.detail}>
                        {(d) => <span class={shell.replPopupDetail}>{d()}</span>}
                      </Show>
                    </button>
                  )}
                </For>
              </div>
              <Show when={activeDoc()}>
                {(doc) => (
                  <div class={shell.replPopupDoc}>
                    <div class={shell.replPopupDocTitle}>{activeItem()?.label}</div>
                    <div>{doc()}</div>
                  </div>
                )}
              </Show>
            </div>
            <div class={shell.replPopupFoot}>
              <span>Tab / ↵ Insert · ↑↓ Move · Esc Close</span>
              <span>{`${String(items().length)} suggestion${items().length === 1 ? "" : "s"}`}</span>
            </div>
          </div>
        </Show>

        <textarea
          ref={(el: HTMLTextAreaElement) => {
            textareaEl = el;
          }}
          id={field.id}
          class={shell.replInputField}
          aria-label={field.label}
          aria-autocomplete="list"
          aria-expanded={visible()}
          rows={1}
          dir="ltr"
          spellcheck={false}
          autocomplete="off"
          autocapitalize="off"
          placeholder="Evaluate Pact 5 code, press Tab to autocomplete, or type :help…"
          disabled={field.running()}
          value={field.value()}
          onInput={(event: InputEvent) => {
            const el = event.currentTarget as HTMLTextAreaElement;
            const pos = el.selectionStart ?? el.value.length;
            field.setValue(el.value);
            setCaretPos(pos);
            setSelectedIdx(0);
            const ctx = extractTokenContext(el.value, pos);
            const shouldOpen =
              ctx !== null &&
              (ctx.mode !== "expr" || ctx.query.length >= 1);
            setExplicitTrigger(false);
            setMenuOpen(shouldOpen);
            queueMicrotask(syncTextareaHeight);
          }}
          onClick={(event: MouseEvent) => {
            const el = event.currentTarget as HTMLTextAreaElement;
            setCaretPos(el.selectionStart ?? el.value.length);
          }}
          onBlur={() => {
            setMenuOpen(false);
            setExplicitTrigger(false);
          }}
          onKeyDown={handleKeyDown}
        />
      </div>
    );
  }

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
      inputHint="Tab Complete · ↵ Run · ⇧↵ Line · ↑↓ History"
      input={renderInput}
      empty={
        <div class={shell.consoleEmpty}>
          <div class={shell.consoleHero}>
            <span class={shell.consoleBadge} aria-hidden="true">
              λ
            </span>
            <div>
              <div class={shell.consoleHeading}>Pact 5 Interactive REPL</div>
              <div class={shell.consoleSub}>
                Live in-browser Pact 5 session with autocomplete (<code>Tab</code> /{" "}
                <code>Ctrl+Space</code>), builtin docs (<code>:doc</code>), and module inspection.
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
