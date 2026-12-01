/**
 * Worker-local active network registry so `virtual:pact-toolbox/network`
 * resolves to the leased worker network inside component and app tests without
 * mocking.
 */

import type { NetworkLike, WorkerSession } from "./fixtures.js";

const KEY = Symbol.for("@pact-toolbox/test/activeSession");

interface GlobalBox {
  [KEY]?: WorkerSession | undefined;
}

export function setActiveWorkerSession(session: WorkerSession | undefined): void {
  (globalThis as GlobalBox)[KEY] = session;
}

export function getActiveWorkerSession(): WorkerSession | undefined {
  return (globalThis as GlobalBox)[KEY];
}

export function getActiveNetwork(): NetworkLike {
  const session = getActiveWorkerSession();
  if (session === undefined) {
    throw new Error(
      "No active @pact-toolbox/test worker lease. Make sure the test runner plugin (@pact-toolbox/vitest or @pact-toolbox/rstest) is configured.",
    );
  }
  return session.network;
}
