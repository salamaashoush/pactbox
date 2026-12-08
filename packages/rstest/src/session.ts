import { type WorkerSession, createWorkerSession, getActiveWorkerSession } from "@pactbox/test";

import { HOST_ENV, type PactboxHostEnv } from "./types.js";

const SESSION_PROMISE_KEY = Symbol.for("@pactbox/rstest/workerSessionPromise");

interface GlobalState {
  [SESSION_PROMISE_KEY]?: Promise<WorkerSession> | undefined;
}

export function readProvidedHostEnv(): PactboxHostEnv | undefined {
  if (typeof process === "undefined" || process.env === undefined) return undefined;
  const raw = process.env[HOST_ENV];
  return raw ? (JSON.parse(raw) as PactboxHostEnv) : undefined;
}

function resolveWorkerId(): string {
  if (typeof process !== "undefined" && process.env !== undefined) {
    return process.env.RSTEST_WORKER_ID ?? "1";
  }
  return "1";
}

/**
 * Ensures this worker has an active leased session. Safe to call from both
 * worker-scoped fixtures (which run before `beforeAll`) and `setup.ts` hooks.
 */
export async function ensureWorkerSession(resetIfIsolated = false): Promise<WorkerSession> {
  const provided = readProvidedHostEnv();
  if (provided === undefined) {
    throw new Error(
      "No active @pactbox/rstest worker session. Add `extends: withPactbox()` in rstest.config.ts.",
    );
  }
  const state = globalThis as GlobalState;
  const workerId = resolveWorkerId();
  const existing = getActiveWorkerSession();

  if (existing !== undefined && (!resetIfIsolated || provided.isolation === "none")) {
    return existing;
  }

  if (!resetIfIsolated && state[SESSION_PROMISE_KEY] !== undefined) {
    return state[SESSION_PROMISE_KEY];
  }

  const pending = createWorkerSession(provided.handle, workerId, {
    ...(provided.homeNamespace !== undefined && { homeNamespace: provided.homeNamespace }),
  }).finally(() => {
    if (state[SESSION_PROMISE_KEY] === pending) {
      state[SESSION_PROMISE_KEY] = undefined;
    }
  });
  state[SESSION_PROMISE_KEY] = pending;
  return pending;
}
