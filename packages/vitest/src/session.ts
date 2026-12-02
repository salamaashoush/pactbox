import { type WorkerSession, createWorkerSession, getActiveWorkerSession } from "@pact-toolbox/test";
import { inject } from "vitest";

import type { PactToolboxProvided } from "./types.js";

const SESSION_PROMISE_KEY = Symbol.for("@pact-toolbox/vitest/workerSessionPromise");

interface GlobalState {
  [SESSION_PROMISE_KEY]?: Promise<WorkerSession> | undefined;
}

function resolveWorkerId(): string {
  if (typeof process !== "undefined" && process.env !== undefined) {
    return process.env.VITEST_POOL_ID ?? process.env.VITEST_WORKER_ID ?? "1";
  }
  return "1";
}

/**
 * Ensures this worker has an active leased session. Safe to call from both
 * worker-scoped fixtures (which run before `beforeAll`) and `setup.ts` hooks.
 *
 * When `resetIfIsolated` is true (called in `beforeAll` at the start of a test
 * file), re-leases when `isolation` is `"test"` or `"file"`, and reuses the
 * existing worker lease when `isolation` is `"none"`.
 */
export async function ensureWorkerSession(resetIfIsolated = false): Promise<WorkerSession> {
  const provided = inject("pactToolbox") as PactToolboxProvided | undefined;
  if (provided === undefined) {
    throw new Error(
      "No active @pact-toolbox/vitest worker session. Add pactToolbox() to plugins in vitest.config.ts.",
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
