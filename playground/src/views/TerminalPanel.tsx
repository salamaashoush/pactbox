import {
  type ShellCommand,
  Terminal,
  ansi,
  createVirtualShell,
  virtualFsToShellFS,
} from "@barqjs/arc-terminal";
import type { VirtualFs } from "@barqjs/arc-workbench";
import { createMemo } from "@barqjs/core";

import type { PactDomain } from "../pact/domain.tsx";

export interface TerminalPanelProps {
  fs: VirtualFs;
  pact: PactDomain;
}

const PACT_SUBCOMMANDS = [
  "check",
  "fmt",
  "test",
  "codegen",
  "plan",
  "deploy",
  "modules",
  "doc",
  "keygen",
  "eval",
  "help",
  "--version",
];

function pactHelp(): string {
  return [
    `${ansi.bold("pact")} — PactBox CLI (browser runtime)`,
    "",
    `${ansi.dim("Usage:")} pact <command> [args]`,
    "",
    `${ansi.dim("Commands:")}`,
    `  ${ansi.cyan("check")} [file...]      Typecheck and validate Pact files`,
    `  ${ansi.cyan("fmt")} [--check] [file] Format Pact files in the workspace`,
    `  ${ansi.cyan("test")} [file...]       Run .repl test suites`,
    `  ${ansi.cyan("codegen")}              Generate TypeScript bindings into src/pact/`,
    `  ${ansi.cyan("plan")} [network]       Preview deployment plan`,
    `  ${ansi.cyan("deploy")}               Deploy project to the active network`,
    `  ${ansi.cyan("modules")} [chain]      List modules deployed on a chain`,
    `  ${ansi.cyan("doc")} <builtin>        Show documentation for a Pact builtin`,
    `  ${ansi.cyan("keygen")}               Generate a fresh Ed25519 keypair`,
    `  ${ansi.cyan("eval")} <expr>          Evaluate a Pact expression`,
    `  ${ansi.cyan("--version")}            Print PactBox version`,
    "",
    `${ansi.dim("Shell:")} ls, cd, cat, pwd, mkdir, rm, cp, mv, grep, find, echo, clear, help`,
  ].join("\r\n");
}

function createPactCommand(fs: VirtualFs, pact: PactDomain): ShellCommand {
  return {
    description: "PactBox smart-contract CLI (check, fmt, test, codegen, deploy, doc, keygen)",
    usage: "pact <subcommand> [args]",
    complete: (ctx) => {
      if (ctx.args.length === 0) {
        return PACT_SUBCOMMANDS.filter((sub) => sub.startsWith(ctx.current));
      }
      return fs.files().filter((file) => file.startsWith(ctx.current));
    },
    async run(ctx) {
      const sub = ctx.args[0];
      if (!sub || sub === "help" || sub === "--help" || sub === "-h") {
        ctx.io.writeln(pactHelp());
        return 0;
      }

      if (sub === "--version" || sub === "-V" || sub === "version") {
        const v = await pact.session.call("version", []);
        ctx.io.writeln(`pact ${v}`);
        return 0;
      }

      if (sub === "keygen") {
        const kp = await pact.session.call("keygen", []);
        if ("error" in kp) {
          ctx.io.writeln(ansi.red(`error: ${kp.error}`));
          return 1;
        }
        ctx.io.writeln(`public: ${ansi.green(kp.public)}`);
        ctx.io.writeln(`secret: ${ansi.dim(kp.secret)}`);
        return 0;
      }

      if (sub === "doc") {
        const name = ctx.args[1];
        if (!name) {
          ctx.io.writeln(ansi.yellow("usage: pact doc <builtin>"));
          return 2;
        }
        const doc = await pact.session.call("builtinDoc", [name]);
        if (doc === null) {
          ctx.io.writeln(ansi.red(`no builtin named "${name}"`));
          return 1;
        }
        ctx.io.writeln(doc.replace(/\r?\n/g, "\r\n"));
        return 0;
      }

      if (sub === "eval") {
        const expr = ctx.args.slice(1).join(" ").trim();
        if (!expr) {
          ctx.io.writeln(ansi.yellow("usage: pact eval <expression>"));
          return 2;
        }
        const res = await pact.session.call("eval", [expr]);
        for (const line of res.output) {
          ctx.io.writeln(line.text);
        }
        if (res.error !== null) {
          ctx.io.writeln(ansi.red(res.error));
          return 1;
        }
        return 0;
      }

      if (sub === "check") {
        const targets =
          ctx.args.length > 1
            ? ctx.args.slice(1)
            : fs.files().filter((file) => file.endsWith(".pact") || file.endsWith(".repl"));
        if (targets.length === 0) {
          ctx.io.writeln(ansi.dim("No .pact or .repl files in workspace."));
          return 0;
        }
        let errors = 0;
        for (const path of targets) {
          const text = fs.read(path);
          if (text === undefined) {
            ctx.io.writeln(ansi.red(`pact check: ${path}: no such file`));
            errors += 1;
            continue;
          }
          const diags = await pact.session.call("check", [path, text]);
          for (const d of diags) {
            const loc = `${path}:${String(d.span.start.line)}:${String(d.span.start.col)}`;
            const badge = d.severity === "error" ? ansi.red("error") : ansi.yellow("warning");
            ctx.io.writeln(`${badge} ${ansi.dim(loc)} ${d.message}`);
            if (d.severity === "error") errors += 1;
          }
        }
        if (errors === 0) {
          ctx.io.writeln(
            ansi.green(`ok: checked ${String(targets.length)} file${targets.length === 1 ? "" : "s"}`),
          );
          return 0;
        }
        ctx.io.writeln(ansi.red(`failed with ${String(errors)} error${errors === 1 ? "" : "s"}`));
        return 1;
      }

      if (sub === "fmt") {
        const checkOnly = ctx.args.includes("--check");
        const explicit = ctx.args.slice(1).filter((arg) => arg !== "--check");
        const targets =
          explicit.length > 0
            ? explicit
            : fs.files().filter((file) => file.endsWith(".pact") || file.endsWith(".repl"));
        let changed = 0;
        let failed = 0;
        for (const path of targets) {
          const text = fs.read(path);
          if (text === undefined) {
            ctx.io.writeln(ansi.red(`pact fmt: ${path}: no such file`));
            failed += 1;
            continue;
          }
          const res = await pact.session.call("format", [text, path.endsWith(".repl"), 80]);
          if ("error" in res) {
            ctx.io.writeln(
              ansi.red(`error: ${path}:${String(res.line)}:${String(res.col)}: ${res.error}`),
            );
            failed += 1;
            continue;
          }
          if (res.text !== text) {
            changed += 1;
            if (checkOnly) {
              ctx.io.writeln(ansi.yellow(`would format ${path}`));
            } else {
              fs.write(path, res.text);
              ctx.io.writeln(`${ansi.green("formatted")} ${path}`);
            }
          }
        }
        if (failed > 0) return 1;
        if (checkOnly && changed > 0) return 1;
        if (changed === 0) ctx.io.writeln(ansi.dim("All Pact files are formatted."));
        return 0;
      }

      if (sub === "test") {
        const explicit = ctx.args.slice(1);
        const targets =
          explicit.length > 0 ? explicit : fs.files().filter((file) => file.endsWith(".repl"));
        if (targets.length === 0) {
          ctx.io.writeln(ansi.dim("No .repl test files in workspace."));
          return 0;
        }
        const allFiles: Record<string, string> = {};
        for (const path of fs.files()) allFiles[path] = fs.read(path) ?? "";
        await pact.session.call("setFiles", [allFiles]);
        let passed = 0;
        let failed = 0;
        for (const path of targets) {
          const res = await pact.session.call("runScript", [path]);
          ctx.io.writeln(ansi.bold(path));
          for (const t of res.tests) {
            if (t.passed) {
              passed += 1;
              ctx.io.writeln(`  ${ansi.green("PASS")} ${t.name}`);
            } else {
              failed += 1;
              ctx.io.writeln(`  ${ansi.red("FAIL")} ${t.name}${t.message ? ` — ${t.message}` : ""}`);
            }
          }
          if (res.error !== null) {
            failed += 1;
            ctx.io.writeln(`  ${ansi.red("ERROR")} ${res.error}`);
          }
        }
        const summary = `${String(passed)} passed, ${String(failed)} failed`;
        ctx.io.writeln(failed === 0 ? ansi.green(summary) : ansi.red(summary));
        return failed === 0 ? 0 : 1;
      }

      if (sub === "codegen") {
        const allFiles: Record<string, string> = {};
        for (const path of fs.files()) allFiles[path] = fs.read(path) ?? "";
        await pact.session.call("setFiles", [allFiles]);
        const meta = await pact.session.call("projectMeta", []);
        const res = await pact.session.call("codegen", [{ runtime: "wasm" }]);
        if ("error" in res) {
          ctx.io.writeln(ansi.red(`error: ${res.error}`));
          return 1;
        }
        for (const err of res.errors) {
          ctx.io.writeln(ansi.red(`error: ${err.message}`));
        }
        const outPrefix = (
          meta !== null && !("error" in meta) ? meta.codegenOut : "src/pact"
        ).replace(/^\/+|\/+$/g, "");
        const written = Object.entries(res.files);
        for (const [rel, contents] of written) {
          const dest = `${outPrefix}/${rel}`;
          fs.write(dest, contents);
          ctx.io.writeln(`${ansi.green("wrote")} ${dest}`);
        }
        return res.errors.length === 0 ? 0 : 1;
      }

      if (sub === "plan") {
        const net = ctx.args[1] ?? pact.currentDeployTarget().networkName ?? "local";
        const allFiles: Record<string, string> = {};
        for (const path of fs.files()) allFiles[path] = fs.read(path) ?? "";
        await pact.session.call("setFiles", [allFiles]);
        const report = await pact.session.call("plan", [net]);
        if ("error" in report) {
          ctx.io.writeln(ansi.red(`error: ${report.error}`));
          return 1;
        }
        for (const step of report.outcomes) {
          ctx.io.writeln(
            `  [chain ${String(step.chain)}] ${ansi.cyan(step.status.padEnd(8))} ${step.step}: ${step.action}`,
          );
        }
        return report.ok ? 0 : 1;
      }

      if (sub === "deploy") {
        ctx.io.writeln(ansi.dim("Deploying to active network…"));
        await pact.deploy();
        ctx.io.writeln(ansi.green("Deploy complete. See Transactions / Deploy panel for details."));
        return 0;
      }

      if (sub === "modules") {
        const chainArg = ctx.args[1] !== undefined ? Number(ctx.args[1]) : pact.chain();
        const list = await pact.listModulesOn(Number.isInteger(chainArg) ? chainArg : 0);
        if ("error" in list) {
          ctx.io.writeln(ansi.red(`error: ${list.error}`));
          return 1;
        }
        for (const name of list.modules) ctx.io.writeln(name);
        ctx.io.writeln(ansi.dim(`${String(list.modules.length)} modules on chain ${String(chainArg)}`));
        return 0;
      }

      ctx.io.writeln(ansi.red(`pact: unknown command "${sub}". Run "pact --help".`));
      return 2;
    },
  };
}

export function TerminalPanel(props: TerminalPanelProps) {
  const backend = createMemo(() =>
    createVirtualShell({
      fs: virtualFsToShellFS(props.fs),
      host: "pactbox",
      user: "dev",
      banner: `${ansi.bold("PactBox Terminal")} ${ansi.dim('— run "pact --help" or POSIX commands (ls, cat, grep, …)')}`,
      commands: {
        pact: createPactCommand(props.fs, props.pact),
      },
    }),
  );

  return <Terminal flush backend={backend()} aria-label="PactBox Terminal" />;
}
