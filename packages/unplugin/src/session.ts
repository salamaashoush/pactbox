import { type ChildProcess, spawn } from "node:child_process";
import { existsSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { type ProjectInfo, projectInfo } from "@pact-toolbox/toolchain";

import type { DevDeployedEvent, DevFailedEvent, DevJson, DevLock, PactToolboxPluginOptions } from "./types.js";
import { readDevJson } from "./virtual.js";

export interface DevSession {
  readonly project: ProjectInfo;
  readonly endpoint: string;
  readonly owned: boolean;
  devJson(): DevJson | null;
  onDeployed(cb: (event: DevDeployedEvent) => void): () => void;
  onFailed(cb: (event: DevFailedEvent) => void): () => void;
  close(): Promise<void>;
  killSync(): void;
}

const SESSION_KEY = Symbol.for("@pact-toolbox/unplugin/sessions");

function sessionRegistry(): Map<string, Promise<DevSession>> {
  const g = globalThis as Record<symbol, Map<string, Promise<DevSession>> | undefined>;
  let map = g[SESSION_KEY];
  if (!map) {
    map = new Map();
    g[SESSION_KEY] = map;
  }
  return map;
}

function canonicalRoot(dir: string): string {
  try {
    return realpathSync(dir);
  } catch {
    return dir;
  }
}

async function healthCheck(endpoint: string): Promise<boolean> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 400);
  try {
    const res = await fetch(`${endpoint.replace(/\/+$/, "")}/health-check`, { signal: controller.signal });
    return res.ok;
  } catch {
    return false;
  } finally {
    clearTimeout(timer);
  }
}

async function readyCheck(endpoint: string): Promise<"ready" | "not-ready" | "unsupported"> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 400);
  try {
    const res = await fetch(`${endpoint.replace(/\/+$/, "")}/dev/ready`, { signal: controller.signal });
    if (res.ok) return "ready";
    if (res.status === 404) return "unsupported";
    return "not-ready";
  } catch {
    return "not-ready";
  } finally {
    clearTimeout(timer);
  }
}

function readLock(root: string): DevLock | null {
  const lockPath = join(root, ".pact", "dev.lock");
  if (!existsSync(lockPath)) return null;
  try {
    return JSON.parse(readFileSync(lockPath, "utf8")) as DevLock;
  } catch {
    return null;
  }
}

function resolveDefaultPactBin(): { command: string; prefixArgs: string[] } {
  const envBin = process.env.PACT_BIN;
  if (envBin) {
    return envBin.endsWith(".mjs") || envBin.endsWith(".js")
      ? { command: process.execPath, prefixArgs: [envBin] }
      : { command: envBin, prefixArgs: [] };
  }
  try {
    const resolved = import.meta.resolve("@pact-toolbox/toolchain");
    const entry = fileURLToPath(resolved);
    const candidate = join(dirname(entry), "bin", "pact.mjs");
    if (existsSync(candidate)) {
      return { command: process.execPath, prefixArgs: [candidate] };
    }
  } catch {
    // fallback to PATH
  }
  return { command: "pact", prefixArgs: [] };
}

function resolveSpawnCommand(pactBin?: string): { command: string; prefixArgs: string[] } {
  if (!pactBin) return resolveDefaultPactBin();
  if (pactBin.endsWith(".mjs") || pactBin.endsWith(".js")) {
    return { command: process.execPath, prefixArgs: [pactBin] };
  }
  return { command: pactBin, prefixArgs: [] };
}

function startEventStream(
  endpoint: string,
  deployedListeners: Set<(ev: DevDeployedEvent) => void>,
  failedListeners: Set<(ev: DevFailedEvent) => void>,
): AbortController {
  const abort = new AbortController();
  const url = `${endpoint.replace(/\/+$/, "")}/dev/events`;

  void (async () => {
    let backoffMs = 200;
    while (!abort.signal.aborted) {
      try {
        const res = await fetch(url, {
          headers: { accept: "text/event-stream" },
          signal: abort.signal,
        });
        if (!res.ok || !res.body) {
          await new Promise((r) => setTimeout(r, backoffMs));
          backoffMs = Math.min(backoffMs * 2, 3000);
          continue;
        }
        backoffMs = 200;
        const reader = res.body.getReader();
        const decoder = new TextDecoder();
        let buffer = "";
        let eventType = "message";
        let dataLines: string[] = [];

        const flush = () => {
          if (dataLines.length === 0) return;
          const payload = dataLines.join("\n");
          dataLines = [];
          try {
            const parsed = JSON.parse(payload) as Record<string, unknown>;
            if (eventType === "deployed") {
              const ev: DevDeployedEvent = {
                revision: Number(parsed.revision ?? 0),
                modules: Array.isArray(parsed.modules) ? (parsed.modules as string[]) : [],
              };
              for (const fn of [...deployedListeners]) fn(ev);
            } else if (eventType === "failed") {
              const ev: DevFailedEvent = {
                file: typeof parsed.file === "string" ? parsed.file : null,
                line: typeof parsed.line === "number" ? parsed.line : null,
                column: typeof parsed.column === "number" ? parsed.column : null,
                message: typeof parsed.message === "string" ? parsed.message : String(payload),
              };
              for (const fn of [...failedListeners]) fn(ev);
            }
          } catch {
            // ignore malformed event lines
          }
          eventType = "message";
        };

        while (!abort.signal.aborted) {
          const { value, done } = await reader.read();
          if (done) break;
          buffer += decoder.decode(value, { stream: true });
          let idx = buffer.indexOf("\n");
          while (idx >= 0) {
            const rawLine = buffer.slice(0, idx).replace(/\r$/, "");
            buffer = buffer.slice(idx + 1);
            if (rawLine === "") {
              flush();
            } else if (rawLine.startsWith("event:")) {
              eventType = rawLine.slice(6).trim();
            } else if (rawLine.startsWith("data:")) {
              dataLines.push(rawLine.slice(5).trim());
            }
            idx = buffer.indexOf("\n");
          }
        }
      } catch {
        if (abort.signal.aborted) break;
        await new Promise((r) => setTimeout(r, backoffMs));
        backoffMs = Math.min(backoffMs * 2, 3000);
      }
    }
  })();

  return abort;
}

/**
 * Attaches to an already-running `pact dev` for the project (via
 * `.pact/dev.lock` + `/health-check`) or spawns one with `--parent-pid` and
 * waits for its initial deploy and codegen to finish before resolving.
 */
export async function ensureDevSession(options: PactToolboxPluginOptions = {}): Promise<DevSession> {
  const startDir = options.root ?? process.cwd();
  const project = projectInfo(startDir);
  const key = canonicalRoot(project.root);
  const registry = sessionRegistry();

  const existing = registry.get(key);
  if (existing) {
    try {
      const session = await existing;
      if (await healthCheck(session.endpoint)) {
        return session;
      }
      if (registry.get(key) === existing) {
        registry.delete(key);
      }
    } catch {
      if (registry.get(key) === existing) {
        registry.delete(key);
      }
    }
  }

  // Re-check after awaiting healthCheck in case another concurrent caller won the race.
  const raced = registry.get(key);
  if (raced) return raced;

  const pending = startOrAttach(project, key, options).catch((err) => {
    if (registry.get(key) === pending) {
      registry.delete(key);
    }
    throw err;
  });
  registry.set(key, pending);
  return pending;
}

async function startOrAttach(
  project: ProjectInfo,
  canonRoot: string,
  options: PactToolboxPluginOptions,
): Promise<DevSession> {
  const log = options.log ?? ((line: string) => console.log(`[pact] ${line}`));
  const lockPath = join(project.root, ".pact", "dev.lock");
  const lock = readLock(project.root);

  if (lock) {
    const lockRoot = lock.root ? canonicalRoot(lock.root) : canonRoot;
    if (lockRoot === canonRoot && (await healthCheck(lock.endpoint))) {
      return createSessionHandle(project, lock.endpoint, null, canonRoot);
    }
    try {
      rmSync(lockPath, { force: true });
    } catch {
      // ignore
    }
  }

  const { command, prefixArgs } = resolveSpawnCommand(options.pactBin);
  const args = [...prefixArgs, "dev", "--parent-pid", String(process.pid)];
  if (options.network) {
    args.push("--network", options.network);
  }

  const child = spawn(command, args, {
    cwd: project.root,
    stdio: ["ignore", "pipe", "pipe"],
    env: { ...process.env, NO_COLOR: "1" },
  });

  const MAX_STDERR_CHARS = 65_536;
  let stderrTail = "";
  let stdoutBuf = "";
  let stderrBuf = "";
  let watching = false;
  let exitedCode: number | null = null;
  let spawnError: Error | null = null;
  const getSpawnError = (): Error | null => spawnError;

  const forwardStream = (chunk: Buffer, isStderr: boolean) => {
    const text = chunk.toString("utf8");
    if (isStderr) {
      stderrTail += text;
      if (stderrTail.length > MAX_STDERR_CHARS) {
        stderrTail = stderrTail.slice(-MAX_STDERR_CHARS);
      }
      stderrBuf += text;
    } else {
      stdoutBuf += text;
    }
    let buf = isStderr ? stderrBuf : stdoutBuf;
    let idx = buf.indexOf("\n");
    while (idx >= 0) {
      const line = buf.slice(0, idx).replace(/\r$/, "");
      buf = buf.slice(idx + 1);
      if (line.length > 0) {
        if (line.includes("Watching for changes")) watching = true;
        log(line);
      }
      idx = buf.indexOf("\n");
    }
    if (isStderr) stderrBuf = buf;
    else stdoutBuf = buf;
  };

  child.stdout?.on("data", (d: Buffer) => forwardStream(d, false));
  child.stderr?.on("data", (d: Buffer) => forwardStream(d, true));
  child.on("error", (err: Error) => {
    spawnError = err;
  });
  child.on("exit", (code) => {
    exitedCode = code ?? 1;
  });

  const deadline = Date.now() + 30_000;
  let endpoint: string | null = null;
  while (Date.now() < deadline) {
    const currentSpawnError = getSpawnError();
    if (currentSpawnError !== null) {
      throw new Error(
        `[pact-toolbox] Failed to spawn \`${command}\`: ${currentSpawnError.message}`,
      );
    }
    if (exitedCode !== null) {
      throw new Error(
        `[pact-toolbox] \`pact dev\` exited early with code ${exitedCode}:\n${stderrTail}`,
      );
    }
    const dev = readDevJson(project.root);
    const currentLock = readLock(project.root);
    const candidate = currentLock?.endpoint ?? dev?.endpoint ?? null;
    if (candidate && dev) {
      const readiness = await readyCheck(candidate);
      if (readiness === "ready" || (readiness === "unsupported" && watching && (await healthCheck(candidate)))) {
        endpoint = candidate;
        break;
      }
    }
    await new Promise((r) => setTimeout(r, 100));
  }

  if (!endpoint) {
    try {
      child.kill("SIGTERM");
    } catch {
      // ignore
    }
    throw new Error(`[pact-toolbox] Timed out waiting for \`pact dev\` to deploy:\n${stderrTail}`);
  }

  return createSessionHandle(project, endpoint, child, canonRoot);
}

function createSessionHandle(
  project: ProjectInfo,
  endpoint: string,
  child: ChildProcess | null,
  canonRoot: string,
): DevSession {
  const deployedListeners = new Set<(ev: DevDeployedEvent) => void>();
  const failedListeners = new Set<(ev: DevFailedEvent) => void>();
  const sseAbort = startEventStream(endpoint, deployedListeners, failedListeners);
  let closed = false;

  const killSync = () => {
    if (closed) return;
    closed = true;
    sseAbort.abort();
    sessionRegistry().delete(canonRoot);
    if (child && !child.killed) {
      try {
        child.kill("SIGTERM");
      } catch {
        // ignore
      }
    }
  };

  const close = async () => {
    if (closed) return;
    const waitExit =
      child && child.exitCode === null
        ? new Promise<void>((resolve) => {
            const t = setTimeout(() => {
              try {
                child.kill("SIGKILL");
              } catch {
                // ignore
              }
              resolve();
            }, 3000);
            child.once("exit", () => {
              clearTimeout(t);
              resolve();
            });
          })
        : Promise.resolve();
    killSync();
    await waitExit;
  };

  return {
    project,
    endpoint,
    owned: child !== null,
    devJson: () => readDevJson(project.root),
    onDeployed(cb) {
      deployedListeners.add(cb);
      return () => deployedListeners.delete(cb);
    },
    onFailed(cb) {
      failedListeners.add(cb);
      return () => failedListeners.delete(cb);
    },
    close,
    killSync,
  };
}
