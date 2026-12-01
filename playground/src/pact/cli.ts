import {
  type ShellCommand,
  type ShellCommandContext,
  type ShellFS,
  type TerminalBackend,
  type UnkernelDistroPreset,
  type UnkernelHostCommand,
  type UnkernelSessionHandle,
  type UnkernelStatus,
  ansi,
  createUnkernelBackend,
  createVirtualShell,
  isUnkernelSupported,
  resolveShellPath,
  toCrlf,
  virtualFsToShellFS,
} from "@barqjs/arc-terminal";
import type { VirtualFs } from "@barqjs/arc-workbench";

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

async function runInteractiveRepl(ctx: ShellCommandContext, session: Session): Promise<number> {
  const { io, fs, cwd, enterRawMode } = ctx;
  let stopFn: ((code?: number) => void) | undefined;
  let line = "";
  let multiline = "";
  let busy = false;

  return enterRawMode({
    async onStart(exit) {
      stopFn = exit;
      let ver = "5";
      try {
        ver = await session.call("version", []);
      } catch {
        // ignore version failure
      }
      io.writeln(ansi.bold(ansi.cyan(`Pact ${ver} interactive REPL`)));
      io.writeln(
        ansi.dim("Type Pact expressions, :load <file>, :doc <name>, :reset, or :quit (Ctrl+D) to exit."),
      );
      io.write(ansi.green("pact> "));
    },
    onData(data) {
      handleReplData(data);
    },
  });

  function prompt() {
    io.write(multiline ? ansi.dim("...   ") : ansi.green("pact> "));
  }

  async function submit(input: string) {
    const trimmed = input.trim();
    if (!multiline && (trimmed === ":quit" || trimmed === ":q" || trimmed === ".exit")) {
      stopFn?.(0);
      return;
    }
    if (!multiline && trimmed === ":help") {
      io.writeln("  :load <file>   Evaluate a .pact or .repl file in the current session");
      io.writeln("  :doc <name>    Show documentation for a Pact builtin");
      io.writeln("  :reset         Reset the REPL session state");
      io.writeln("  :quit / Ctrl+D Return to shell");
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
        io.write(toCrlf(`${doc.trim()}\n`));
      } else {
        io.writeln(ansi.yellow(`No documentation found for '${name}'.`));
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
    for (const ch of clean) {
      if (ch === "\x04" && line === "" && multiline === "") {
        io.write("\r\n");
        stopFn?.(0);
        return;
      }
      if (ch === "\x03") {
        line = "";
        multiline = "";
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

const KADENA_TOOL_SHIM = `#!/bin/sh
set -eu
tool=$(basename "$0")
case "$tool" in
  kda-chainweb-node) tool="chainweb-node" ;;
esac
bin="\${HOME:-/root}/.local/bin"
dest="$bin/$tool"

if [ -x "$dest" ] && [ "$(head -c 4 "$dest" 2>/dev/null | od -An -tx1 | tr -d ' \\n')" = "7f454c46" ]; then
  exec "$dest" "$@"
fi

mkdir -p "$bin"
url="http://kadena.local/bin/$tool"
tmp="$dest.part.$$"
trap 'rm -f "$tmp"' EXIT INT TERM

echo "[kadena] installing $tool (aarch64 Linux ELF) from playground..." >&2
ok=0
if command -v curl >/dev/null 2>&1; then
  curl -fsSL "$url" -o "$tmp" && ok=1 || ok=0
elif command -v wget >/dev/null 2>&1; then
  wget -q -O "$tmp" "$url" && ok=1 || ok=0
else
  echo "[kadena] neither curl nor wget is installed" >&2
fi

if [ "$ok" = 1 ] && [ "$(head -c 4 "$tmp" 2>/dev/null | od -An -tx1 | tr -d ' \\n')" = "7f454c46" ]; then
  chmod 755 "$tmp"
  mv -f "$tmp" "$dest"
  trap - EXIT INT TERM
  echo "[kadena] installed $dest" >&2
  exec "$dest" "$@"
fi

rm -f "$tmp"
trap - EXIT INT TERM

if [ "$tool" = "pact" ] && command -v pact-wasm >/dev/null 2>&1; then
  echo "[kadena] native Linux binary not hosted; running browser Wasm pact CLI" >&2
  exec pact-wasm "$@"
fi

echo "[kadena] $tool Linux binary is not hosted on this server." >&2
echo "[kadena] Build it locally at the repo root with: just linux-bins" >&2
exit 127
`;

function createPactWasmHostCommand(vfs: VirtualFs, session: Session): UnkernelHostCommand {
  const pactCmd = createPactCommand(session);
  const shellFs = virtualFsToShellFS(vfs);
  return async (ctx) => {
    const outWriter = ctx.stdout.getWriter();
    const errWriter = ctx.stderr.getWriter();
    const outChunks: string[] = [];
    const errChunks: string[] = [];

    const cwd = ctx.cwd.startsWith("/workspace")
      ? ctx.cwd.slice("/workspace".length).replace(/^\/+/, "")
      : "";

    const noopIo = {
      write(data: string | Uint8Array) {
        outChunks.push(typeof data === "string" ? data : new TextDecoder().decode(data));
      },
      writeln(line = "") {
        outChunks.push(`${line}\n`);
      },
      clear() {},
      onData() {
        return () => {};
      },
      onResize() {
        return () => {};
      },
      getDimensions() {
        return { cols: ctx.cols || 80, rows: ctx.rows || 24 };
      },
    };

    try {
      const code = await pactCmd.run({
        args: ctx.args,
        rawArgs: ctx.args.join(" "),
        stdin: "",
        cwd,
        env: { ...ctx.env },
        fs: shellFs,
        io: noopIo,
        signal: ctx.signal,
        stdout: (text) => outChunks.push(text),
        stderr: (text) => errChunks.push(text),
        setCwd: () => {},
        enterRawMode: async () => {
          errChunks.push("pact-wasm: interactive REPL requires native Linux `pact` binary (`just linux-bins`) or Quick Shell.\n");
          return 1;
        },
      });
      if (outChunks.length > 0) await outWriter.write(outChunks.join(""));
      if (errChunks.length > 0) await errWriter.write(errChunks.join(""));
      return typeof code === "number" ? code : 0;
    } finally {
      outWriter.releaseLock();
      errWriter.releaseLock();
    }
  };
}

export interface KadenaLinuxBackendOptions {
  /** Linux distro preset (`"alpine"` or `"debian"`). @default "alpine" */
  readonly distro?: UnkernelDistroPreset;
  /** Guest memory size in MiB. @default 1024 */
  readonly memoryMiB?: number;
  /** Called as VM boot status changes. */
  readonly onStatus?: (status: UnkernelStatus, detail?: string) => void;
  /** Called once Linux user space & Kadena CLI shims are ready. */
  readonly onReady?: (handle: UnkernelSessionHandle) => void;
  /** Called when the Linux guest writes/deletes/renames a file inside `/workspace`. */
  readonly onWorkspaceChange?: (path: string) => void;
}

/**
 * Boots a real `aarch64` Linux kernel in WebAssembly via `pithings/unkernel`,
 * mounting the Playground `VirtualFs` bidirectionally at `/workspace`,
 * enabling full Linux networking + persistent IndexedDB ext4 storage (`kwdata`),
 * and wiring lazy-installed native `aarch64` binaries for `pact`, `pactup`, and
 * `chainweb-node` alongside `unkernel`'s built-in `node`/`bun`/`uv` shims.
 */
interface GlobalUnkernelLifecycle {
  __PACT_UNKERNEL_STOP__?: Promise<void>;
  __PACT_UNKERNEL_ACTIVE__?: UnkernelSessionHandle;
}

/**
 * Serializes Linux VM shutdown before booting a replacement so two 256 MiB
 * `WebAssembly.Memory` arenas never overlap on HMR, restart, or distro switch.
 */
async function waitForPreviousLinuxVm(): Promise<void> {
  const g = globalThis as GlobalUnkernelLifecycle;
  const active = g.__PACT_UNKERNEL_ACTIVE__;
  if (active !== undefined) {
    g.__PACT_UNKERNEL_ACTIVE__ = undefined;
    const stopP = active.stop().catch(() => {});
    g.__PACT_UNKERNEL_STOP__ = stopP;
    await stopP;
  } else if (g.__PACT_UNKERNEL_STOP__ !== undefined) {
    await g.__PACT_UNKERNEL_STOP__.catch(() => {});
  }
}

export function createKadenaLinuxBackend(
  vfs: VirtualFs,
  session: Session,
  options: KadenaLinuxBackendOptions = {},
): TerminalBackend {
  const distro = options.distro ?? "alpine";
  const g = globalThis as GlobalUnkernelLifecycle;
  let ownHandle: UnkernelSessionHandle | undefined;

  const inner = createUnkernelBackend({
    distro,
    // 256 MiB keeps contiguous main-thread WASM memory well below browser OOM
    // thresholds while leaving plenty of RAM for Alpine/Debian + pact + bun/node.
    memoryMiB: options.memoryMiB ?? 256,
    persist: true,
    dataDiskName: "kadena-playground",
    runtime: () => import("unkernel/web"),
    net: {
      routes: {
        "kadena.local": (req) => {
          const pathname = new URL(req.url).pathname;
          const mapped = pathname.startsWith("/bin/")
            ? `/_kadena-bin/${pathname.slice("/bin/".length)}`
            : pathname;
          const target = new URL(mapped, window.location.origin);
          return fetch(target, { method: req.method });
        },
      },
    },
    workspace: {
      mountPath: "/workspace",
      fs: virtualFsToShellFS(vfs),
      onGuestChange(change) {
        options.onWorkspaceChange?.(change.path);
      },
    },
    mounts: {
      "/opt/kadena/bin": {
        readOnly: true,
        files: {
          pact: { content: KADENA_TOOL_SHIM, mode: 0o755 },
          pactup: { content: KADENA_TOOL_SHIM, mode: 0o755 },
          "chainweb-node": { content: KADENA_TOOL_SHIM, mode: 0o755 },
        },
      },
    },
    commands: {
      "pact-wasm": createPactWasmHostCommand(vfs, session),
    },
    initShellCommands: ["cd /workspace"],
    onStatus: options.onStatus,
    async onReady(handle) {
      ownHandle = handle;
      g.__PACT_UNKERNEL_ACTIVE__ = handle;
      // Expose `pact`, `pactup`, and `chainweb-node` on the default system PATH silently.
      await handle
        .exec(
          "/bin/sh",
          [
            "-c",
            "mkdir -p /usr/local/bin && ln -sf /opt/kadena/bin/pact /usr/local/bin/pact && ln -sf /opt/kadena/bin/pactup /usr/local/bin/pactup && ln -sf /opt/kadena/bin/chainweb-node /usr/local/bin/chainweb-node && ln -sf /opt/kadena/bin/chainweb-node /usr/local/bin/kda-chainweb-node",
          ],
          { user: "root" },
        )
        .catch(() => {});
      options.onReady?.(handle);
    },
  });

  return {
    name: inner.name,
    async start(io) {
      await waitForPreviousLinuxVm();
      await inner.start(io);
    },
    resize(cols, rows) {
      inner.resize?.(cols, rows);
    },
    dispose() {
      const handle = ownHandle;
      ownHandle = undefined;
      if (handle !== undefined) {
        if (g.__PACT_UNKERNEL_ACTIVE__ === handle) {
          g.__PACT_UNKERNEL_ACTIVE__ = undefined;
        }
        g.__PACT_UNKERNEL_STOP__ = handle.stop().catch(() => {});
      }
      inner.dispose?.();
    },
  };
}

function createLinuxCommand(vfs: VirtualFs, session: Session): ShellCommand {
  return {
    description: "Check or boot a Linux-in-Wasm VM via pithings/unkernel",
    usage: "linux [alpine|debian|base|<erofs-url>]",
    async run({ args, stdout, stderr, io }) {
      const support = isUnkernelSupported();
      const distro = args[0];
      if (!distro) {
        stdout(`${ansi.bold("unkernel")} — Linux on WebAssembly (pithings/unkernel)\n`);
        stdout(
          `  JSPI support: ${support.supported ? ansi.green("available") : ansi.yellow(`unavailable (${support.reason})`)}\n`,
        );
        stdout(`  Usage: ${ansi.cyan("linux alpine")} | ${ansi.cyan("linux debian")} | ${ansi.cyan("linux base")}\n`);
        return 0;
      }
      if (!support.supported) {
        stderr(`${support.reason}\n`);
        return 1;
      }
      const vm = createKadenaLinuxBackend(vfs, session, { distro });
      try {
        await vm.start(io);
      } finally {
        vm.dispose?.();
      }
      return 0;
    },
  };
}

/**
 * Creates the instant zero-download virtual shell fallback synced bidirectionally
 * with the workspace `VirtualFs` and the live Wasm `Session`.
 */
export function createPactTerminalBackend(vfs: VirtualFs, session: Session): TerminalBackend {
  return createVirtualShell({
    fs: virtualFsToShellFS(vfs),
    user: "pact",
    host: "playground",
    banner: `${ansi.bold(ansi.cyan("Kadena Pact 5 Quick Shell"))} ${ansi.dim("(wterm + browser Wasm)")}\n${ansi.dim("Type `pact help` for Pact CLI commands, `pact repl` for interactive REPL, or switch to Alpine/Debian Linux above.")}`,
    commands: {
      pact: createPactCommand(session),
      linux: createLinuxCommand(vfs, session),
    },
  });
}
