import {
  type ShellCommand,
  type ShellCommandContext,
  type ShellFS,
  type TerminalBackend,
  ansi,
  createVirtualShell,
  resolveShellPath,
  toCrlf,
  virtualFsToShellFS,
} from "@barqjs/arc-terminal";
import type { VirtualFs } from "@barqjs/arc-workbench";

import {
  REPL_COMMANDS,
  formatDocForConsole,
  formatHelpForConsole,
} from "../views/PactConsole.tsx";
import type { Session } from "./session.ts";

const PACT_SUBCOMMANDS = [
  "repl",
  "test",
  "check",
  "fmt",
  "eval",
  "doc",
  "keygen",
  "accounts",
  "modules",
  "plan",
  "version",
  "help",
] as const;

function isPactOrRepl(path: string): boolean {
  return path.endsWith(".pact") || path.endsWith(".repl");
}

function resolveTargets(fs: ShellFS, cwd: string, args: readonly string[], predicate: (p: string) => boolean): string[] {
  if (args.length > 0) {
    return args.map((a) => resolveShellPath(cwd, a));
  }
  const prefix = cwd ? `${cwd}/` : "";
  return fs.files().filter((f) => (!prefix || f.startsWith(prefix)) && predicate(f));
}

function longestCommonPrefix(items: readonly string[]): string {
  if (items.length === 0) return "";
  let prefix = items[0]!;
  for (let i = 1; i < items.length; i++) {
    const item = items[i]!;
    let j = 0;
    while (j < prefix.length && j < item.length && prefix[j] === item[j]) j++;
    prefix = prefix.slice(0, j);
    if (!prefix) break;
  }
  return prefix;
}

const REPL_TOKEN_CHAR = /[A-Za-z0-9%#+\-_&$@<>=^?*!|/~.:]/;

async function runInteractiveRepl(ctx: ShellCommandContext, session: Session): Promise<number> {
  const { io, fs, cwd, enterRawMode } = ctx;
  let stopFn: ((code?: number) => void) | undefined;
  let line = "";
  let multiline = "";
  let busy = false;
  const history: string[] = [];
  let histIdx = -1;
  let draft = "";
  let builtinNames: string[] = [];
  let moduleNames: string[] = [];

  return enterRawMode({
    async onStart(exit) {
      stopFn = exit;
      let ver = "5";
      try {
        const [v, pages, mods] = await Promise.all([
          session.call("version", []),
          session.call("builtinPages", []),
          session.call("modules", [0]).catch(() => ({ modules: [] as string[] })),
        ]);
        ver = v;
        builtinNames = pages.map(([name]) => name).sort();
        if ("modules" in mods) moduleNames = mods.modules;
      } catch {
        // ignore startup metadata failures
      }
      io.writeln(ansi.bold(ansi.cyan(`Pact ${ver} interactive REPL`)));
      io.writeln(
        ansi.dim("Type Pact expressions, press Tab to autocomplete, ↑/↓ for history, :help for commands, or :quit (Ctrl+D) to exit."),
      );
      io.write(ansi.green("pact> "));
    },
    onData(data) {
      handleReplData(data);
    },
  });

  function promptStr(): string {
    return multiline ? ansi.dim("...   ") : ansi.green("pact> ");
  }

  function prompt() {
    io.write(promptStr());
  }

  function redrawLine(next: string) {
    io.write(`\r\x1b[2K${promptStr()}${next}`);
    line = next;
  }

  function completeCurrentLine() {
    const before = line;
    let candidates: string[] = [];
    let replaceStart = before.length;

    if (!multiline && /^\s*:[^\s]*$/.test(before)) {
      const m = /(:[^\s]*)$/.exec(before)!;
      replaceStart = before.length - m[1]!.length;
      const prefix = m[1]!;
      candidates = [...REPL_COMMANDS.map((c) => c.name), ":quit"].filter((c) => c.startsWith(prefix));
    } else if (!multiline && /^\s*:load\s+([^\s]*)$/.test(before)) {
      const m = /^\s*:load\s+([^\s]*)$/.exec(before)!;
      const prefix = m[1]!;
      replaceStart = before.length - prefix.length;
      candidates = fs
        .files()
        .filter((f) => isPactOrRepl(f) && f.startsWith(prefix))
        .sort();
    } else if (!multiline && /^\s*:(?:doc|builtins)\s+([^\s]*)$/.test(before)) {
      const m = /^\s*:(?:doc|builtins)\s+([^\s]*)$/.exec(before)!;
      const prefix = m[1]!;
      replaceStart = before.length - prefix.length;
      candidates = builtinNames.filter((n) => n.startsWith(prefix));
    } else if (!multiline && /^\s*:describe\s+([^\s]*)$/.test(before)) {
      const m = /^\s*:describe\s+([^\s]*)$/.exec(before)!;
      const prefix = m[1]!;
      replaceStart = before.length - prefix.length;
      candidates = moduleNames.filter((n) => n.startsWith(prefix));
    } else {
      let start = before.length;
      while (start > 0 && REPL_TOKEN_CHAR.test(before[start - 1]!)) start--;
      const prefix = before.slice(start);
      replaceStart = start;
      const pool = [...moduleNames, ...builtinNames];
      candidates = pool.filter((n) => n.startsWith(prefix));
    }

    if (candidates.length === 0) return;
    if (candidates.length === 1) {
      const only = candidates[0]!;
      redrawLine(`${before.slice(0, replaceStart)}${only}`);
      return;
    }
    const lcp = longestCommonPrefix(candidates);
    const currentTok = before.slice(replaceStart);
    if (lcp.length > currentTok.length) {
      redrawLine(`${before.slice(0, replaceStart)}${lcp}`);
      return;
    }
    // Show matching candidates cleanly and redraw prompt.
    io.write("\r\n");
    const shown = candidates.slice(0, 32);
    const colW = Math.min(24, Math.max(...shown.map((s) => s.length)) + 2);
    const cols = 4;
    for (let i = 0; i < shown.length; i += cols) {
      io.writeln(
        "  " +
          shown
            .slice(i, i + cols)
            .map((s) => ansi.cyan(s.padEnd(colW)))
            .join("")
            .trimEnd(),
      );
    }
    if (candidates.length > shown.length) {
      io.writeln(ansi.dim(`  …and ${String(candidates.length - shown.length)} more`));
    }
    redrawLine(before);
  }

  async function submit(input: string) {
    const trimmed = input.trim();
    if (trimmed && history[history.length - 1] !== input) {
      history.push(input);
    }
    histIdx = -1;
    draft = "";

    if (!multiline && (trimmed === ":quit" || trimmed === ":q" || trimmed === ".exit")) {
      stopFn?.(0);
      return;
    }
    if (!multiline && (trimmed === ":clear" || trimmed === ":cls")) {
      io.clear();
      prompt();
      return;
    }
    if (!multiline && (trimmed === ":help" || trimmed === ":h" || trimmed.startsWith(":help ") || trimmed.startsWith(":h "))) {
      const topic = trimmed.replace(/^:h(?:elp)?\s*/, "").trim();
      io.write(toCrlf(`${formatHelpForConsole(topic || undefined)}\n`));
      prompt();
      return;
    }
    if (!multiline && (trimmed === ":builtins" || trimmed.startsWith(":builtins "))) {
      const filter = trimmed.slice(9).trim().toLowerCase();
      const matches = builtinNames.filter((n) => !filter || n.toLowerCase().includes(filter));
      if (matches.length === 0) {
        io.writeln(ansi.yellow(`No Pact 5 builtins match '${filter}'.`));
      } else {
        const colW = Math.min(24, Math.max(...matches.map((s) => s.length)) + 2);
        io.writeln(ansi.bold(ansi.cyan(`Pact 5 builtins (${String(matches.length)})`)));
        for (let i = 0; i < matches.length; i += 4) {
          io.writeln(
            "  " +
              matches
                .slice(i, i + 4)
                .map((s) => s.padEnd(colW))
                .join("")
                .trimEnd(),
          );
        }
      }
      prompt();
      return;
    }
    if (!multiline && trimmed === ":modules") {
      const mods = await session.call("modules", [0]);
      if ("error" in mods) {
        io.writeln(ansi.red(mods.error));
      } else {
        moduleNames = mods.modules;
        for (const m of mods.modules) io.writeln(`  ${ansi.green(m)}`);
      }
      prompt();
      return;
    }
    if (!multiline && trimmed === ":reset") {
      await session.call("reset", []);
      io.writeln(ansi.dim("Session reset."));
      prompt();
      return;
    }
    if (!multiline && trimmed.startsWith(":load ")) {
      const target = resolveShellPath(cwd, trimmed.slice(6).trim());
      if (!fs.exists(target)) {
        io.writeln(ansi.red(`File not found: ${target}`));
        prompt();
        return;
      }
      const res = await session.call("runScript", [target]);
      for (const out of res.output) io.write(toCrlf(`${out.text}\n`));
      if (res.error) {
        io.writeln(ansi.red(res.error));
      } else {
        io.writeln(ansi.green(`Loaded ${target}`));
      }
      prompt();
      return;
    }
    if (!multiline && trimmed.startsWith(":doc ")) {
      const name = trimmed.slice(5).trim();
      const doc = await session.call("builtinDoc", [name]);
      if (doc) {
        io.write(toCrlf(`${formatDocForConsole(doc)}\n`));
      } else {
        const suggestions = builtinNames.filter((n) => n.toLowerCase().includes(name.toLowerCase())).slice(0, 6);
        io.writeln(
          ansi.yellow(
            `No documentation found for '${name}'.${suggestions.length > 0 ? ` Did you mean: ${suggestions.join(", ")}?` : ""}`,
          ),
        );
      }
      prompt();
      return;
    }

    const combined = multiline ? `${multiline}\n${input}` : input;
    if (combined.trim() === "") {
      multiline = "";
      prompt();
      return;
    }

    const incomplete = await session.call("isIncomplete", [combined]);
    if (incomplete) {
      multiline = combined;
      prompt();
      return;
    }
    multiline = "";

    const res = await session.call("eval", [combined]);
    for (const out of res.output) {
      io.write(toCrlf(`${out.text}\n`));
    }
    if (res.error) {
      io.writeln(ansi.red(res.error));
    }
    prompt();
  }

  function handleReplData(raw: string) {
    if (busy) {
      if (raw === "\x03") {
        session.stop();
        busy = false;
        multiline = "";
        line = "";
        io.write("^C\r\n");
        prompt();
      }
      return;
    }
    const clean = raw.replace(/\x1b\[200~/g, "").replace(/\x1b\[201~/g, "");
    for (let i = 0; i < clean.length; i++) {
      const ch = clean[i]!;
      // Handle ANSI escape sequences (Up / Down arrow history recall).
      if (ch === "\x1b" && clean[i + 1] === "[") {
        const code = clean[i + 2];
        i += 2;
        if (code === "A" && history.length > 0) {
          if (histIdx === -1) {
            draft = line;
            histIdx = history.length - 1;
          } else if (histIdx > 0) {
            histIdx--;
          }
          redrawLine(history[histIdx] ?? "");
        } else if (code === "B" && histIdx !== -1) {
          if (histIdx < history.length - 1) {
            histIdx++;
            redrawLine(history[histIdx] ?? "");
          } else {
            histIdx = -1;
            redrawLine(draft);
          }
        }
        continue;
      }
      if (ch === "\t") {
        completeCurrentLine();
        continue;
      }
      if (ch === "\x0c") {
        io.clear();
        redrawLine(line);
        continue;
      }
      if (ch === "\x04" && line === "" && multiline === "") {
        io.write("\r\n");
        stopFn?.(0);
        return;
      }
      if (ch === "\x03") {
        line = "";
        multiline = "";
        histIdx = -1;
        io.write("^C\r\n");
        prompt();
        continue;
      }
      if (ch === "\r" || ch === "\n") {
        io.write("\r\n");
        const submitted = line;
        line = "";
        busy = true;
        void submit(submitted)
          .catch((err: unknown) => {
            io.writeln(ansi.red(err instanceof Error ? err.message : String(err)));
            prompt();
          })
          .finally(() => {
            busy = false;
          });
        continue;
      }
      if (ch === "\x7f" || ch === "\b") {
        if (line.length > 0) {
          line = line.slice(0, -1);
          io.write("\b \b");
        }
        continue;
      }
      if (ch >= " ") {
        line += ch;
        io.write(ch);
      }
    }
  }
}

function createPactCommand(session: Session): ShellCommand {
  return {
    description: "Pact 5 Wasm toolchain CLI (repl, test, check, fmt, eval, doc, keygen, ...)",
    usage: "pact <subcommand> [args...]",
    complete({ args, current, cwd, fs }) {
      if (args.length === 0) {
        return PACT_SUBCOMMANDS.filter((sub) => sub.startsWith(current));
      }
      const prefix = cwd ? `${cwd}/` : "";
      return fs
        .files()
        .map((f) => (prefix && f.startsWith(prefix) ? f.slice(prefix.length) : f))
        .filter((f) => f.startsWith(current));
    },
    async run(ctx) {
      const { args, cwd, fs, stdout, stderr } = ctx;
      const sub = args[0] ?? "repl";
      const rest = args.slice(1);

      switch (sub) {
        case "help":
        case "--help":
        case "-h": {
          stdout(`${ansi.bold("pact")} — Kadena Pact 5 browser toolchain\n\n`);
          stdout(`  ${ansi.cyan("pact repl")}                  Interactive Pact REPL (default)\n`);
          stdout(`  ${ansi.cyan("pact test [file...]")}        Run .repl test scripts\n`);
          stdout(`  ${ansi.cyan("pact check [file...]")}       Static syntax, lowering & type check\n`);
          stdout(`  ${ansi.cyan("pact fmt [-w|--check] ...")}  Format Pact source files\n`);
          stdout(`  ${ansi.cyan("pact eval <expr>")}           Evaluate a Pact expression\n`);
          stdout(`  ${ansi.cyan("pact doc <native>")}          Print builtin documentation\n`);
          stdout(`  ${ansi.cyan("pact keygen")}                Generate an Ed25519 keypair\n`);
          stdout(`  ${ansi.cyan("pact accounts")}              List local devnet accounts\n`);
          stdout(`  ${ansi.cyan("pact modules [chain]")}       List deployed modules on devnet\n`);
          stdout(`  ${ansi.cyan("pact plan [network]")}        Preview project deployment plan\n`);
          stdout(`  ${ansi.cyan("pact version")}               Show toolchain version\n`);
          return 0;
        }

        case "version":
        case "--version":
        case "-V": {
          const ver = await session.call("version", []);
          stdout(`pact ${ver} (wasm32)\n`);
          return 0;
        }

        case "repl": {
          return runInteractiveRepl(ctx, session);
        }

        case "eval": {
          const expr = rest.join(" ").trim();
          if (!expr) {
            stderr("usage: pact eval <expression>\n");
            return 1;
          }
          const res = await session.call("eval", [expr]);
          for (const out of res.output) stdout(`${out.text}\n`);
          if (res.error) {
            stderr(`${res.error}\n`);
            return 1;
          }
          return 0;
        }

        case "test": {
          const targets = resolveTargets(fs, cwd, rest, (p) => p.endsWith(".repl"));
          if (targets.length === 0) {
            stderr("No .repl test files found.\n");
            return 1;
          }
          let totalPass = 0;
          let totalFail = 0;
          let failedFiles = 0;

          for (const path of targets) {
            if (!fs.exists(path)) {
              stderr(`pact test: file not found: ${path}\n`);
              failedFiles++;
              continue;
            }
            stdout(`${ansi.bold(path)}\n`);
            const res = await session.call("runScript", [path]);
            for (const t of res.tests) {
              if (t.passed) {
                totalPass++;
                stdout(`  ${ansi.green("✓")} ${t.name}\n`);
              } else {
                totalFail++;
                stdout(`  ${ansi.red("✗")} ${t.name}${t.message ? ` — ${ansi.red(t.message)}` : ""}\n`);
              }
            }
            if (res.error) {
              failedFiles++;
              const loc = res.errorSpan ? `${res.errorSpan.source}:${res.errorSpan.start.line + 1}:${res.errorSpan.start.col + 1}: ` : "";
              stderr(`  ${loc}${res.error}\n`);
            } else if (res.tests.length === 0) {
              for (const out of res.output) stdout(`  ${ansi.dim(out.text)}\n`);
              stdout(`  ${ansi.green("✓")} ok\n`);
            }
          }

          const summary = `${totalPass} passed, ${totalFail} failed`;
          stdout(`\n${totalFail === 0 && failedFiles === 0 ? ansi.green(summary) : ansi.red(summary)}\n`);
          return totalFail === 0 && failedFiles === 0 ? 0 : 1;
        }

        case "check": {
          const targets = resolveTargets(fs, cwd, rest, isPactOrRepl);
          if (targets.length === 0) {
            stderr("No .pact or .repl files found.\n");
            return 1;
          }
          let errors = 0;
          let warnings = 0;
          for (const path of targets) {
            const text = fs.read(path);
            if (text === undefined) {
              stderr(`pact check: file not found: ${path}\n`);
              errors++;
              continue;
            }
            const diags = await session.call("check", [path, text]);
            for (const d of diags) {
              const loc = `${path}:${d.span.start.line + 1}:${d.span.start.col + 1}`;
              if (d.severity === "error") {
                errors++;
                stdout(`${ansi.red("error")}[${d.kind}] ${ansi.bold(loc)}: ${d.message}\n`);
              } else {
                warnings++;
                stdout(`${ansi.yellow("warning")}[${d.kind}] ${ansi.bold(loc)}: ${d.message}\n`);
              }
            }
          }
          if (errors === 0 && warnings === 0) {
            stdout(ansi.green(`Checked ${targets.length} file(s): 0 errors, 0 warnings.\n`));
          } else {
            stdout(`\nChecked ${targets.length} file(s): ${errors} error(s), ${warnings} warning(s).\n`);
          }
          return errors === 0 ? 0 : 1;
        }

        case "fmt": {
          let write = false;
          let checkOnly = false;
          const fileArgs: string[] = [];
          for (const a of rest) {
            if (a === "-w" || a === "--write") write = true;
            else if (a === "--check") checkOnly = true;
            else fileArgs.push(a);
          }
          const targets = resolveTargets(fs, cwd, fileArgs, isPactOrRepl);
          if (targets.length === 0) {
            stderr("No .pact or .repl files found.\n");
            return 1;
          }
          let unformatted = 0;
          for (const path of targets) {
            const text = fs.read(path);
            if (text === undefined) {
              stderr(`pact fmt: file not found: ${path}\n`);
              return 1;
            }
            const res = await session.call("format", [text, path.endsWith(".repl"), 100]);
            if ("error" in res) {
              stderr(`${path}:${res.line + 1}:${res.col + 1}: ${res.error}\n`);
              return 1;
            }
            const changed = res.text !== text;
            if (checkOnly) {
              if (changed) {
                unformatted++;
                stdout(`${ansi.yellow("unformatted")} ${path}\n`);
              }
            } else if (write) {
              if (changed) {
                fs.write(path, res.text);
                stdout(`${ansi.green("formatted")} ${path}\n`);
              }
            } else {
              stdout(res.text);
              if (!res.text.endsWith("\n")) stdout("\n");
            }
          }
          if (checkOnly && unformatted === 0) {
            stdout(ansi.green(`All ${targets.length} file(s) formatted.\n`));
          }
          return unformatted === 0 ? 0 : 1;
        }

        case "doc": {
          const name = rest[0];
          if (!name) {
            stderr("usage: pact doc <builtin>\n");
            return 1;
          }
          const doc = await session.call("builtinDoc", [name]);
          if (!doc) {
            stderr(`pact doc: unknown builtin '${name}'\n`);
            return 1;
          }
          stdout(`${doc.trim()}\n`);
          return 0;
        }

        case "keygen": {
          const pair = await session.call("keygen", []);
          if ("error" in pair) {
            stderr(`${pair.error}\n`);
            return 1;
          }
          stdout(`${ansi.cyan("public:")} ${pair.public}\n`);
          stdout(`${ansi.yellow("secret:")} ${pair.secret}\n`);
          return 0;
        }

        case "accounts": {
          const net = await session.call("devAccounts", []);
          if ("error" in net) {
            stderr(`${net.error}\n`);
            return 1;
          }
          for (const acc of net.accounts) {
            stdout(`${ansi.cyan(acc.name.padEnd(12))} ${acc.account}\n`);
          }
          return 0;
        }

        case "modules": {
          const chain = rest[0] !== undefined ? Number(rest[0]) : 0;
          const list = await session.call("modules", [Number.isFinite(chain) ? chain : 0]);
          if ("error" in list) {
            stderr(`${list.error}\n`);
            return 1;
          }
          for (const mod of list.modules) stdout(`${mod}\n`);
          return 0;
        }

        case "plan": {
          const network = rest[0] ?? "devnet";
          const report = await session.call("plan", [network]);
          if ("error" in report) {
            stderr(`${report.error}\n`);
            return 1;
          }
          for (const out of report.outcomes) {
            const color = out.status === "failed" || out.status === "refused" ? ansi.red : ansi.green;
            stdout(`[chain ${out.chain}] ${color(out.status.padEnd(9))} ${out.step} ${ansi.dim(out.detail)}\n`);
          }
          return report.ok ? 0 : 1;
        }

        default: {
          stderr(`pact: unknown subcommand '${sub}'. Run 'pact help' for usage.\n`);
          return 1;
        }
      }
    },
  };
}

/**
 * Creates the instant zero-download Pact 5 virtual shell synced bidirectionally
 * with the workspace `VirtualFs` and the live Wasm `Session`.
 */
export function createPactTerminalBackend(vfs: VirtualFs, session: Session): TerminalBackend {
  return createVirtualShell({
    fs: virtualFsToShellFS(vfs),
    user: "pact",
    host: "playground",
    banner: `${ansi.bold(ansi.cyan("Kadena Pact 5 Shell"))} ${ansi.dim("(browser Wasm)")}\n${ansi.dim("Type `pact help` for CLI commands, or `pact repl` for an interactive Pact 5 REPL with Tab completion.")}`,
    commands: {
      pact: createPactCommand(session),
    },
  });
}
