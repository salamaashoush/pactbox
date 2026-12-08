/**
 * Worker-local active network registry so `virtual:pactbox/network`
 * resolves to the leased worker network inside component and app tests without
 * mocking.
 */

import type { NetworkLike, WorkerSession } from "./fixtures.js";

const KEY = Symbol.for("@pactbox/test/activeSession");
const LISTENERS_KEY = Symbol.for("@pactbox/test/sessionListeners");

type SessionListener = (session: WorkerSession | undefined) => void;

interface GlobalBox {
  [KEY]?: WorkerSession | undefined;
  [LISTENERS_KEY]?: Set<SessionListener>;
}

function listeners(): Set<SessionListener> {
  const box = globalThis as GlobalBox;
  box[LISTENERS_KEY] ??= new Set();
  return box[LISTENERS_KEY];
}

export function setActiveWorkerSession(session: WorkerSession | undefined): void {
  (globalThis as GlobalBox)[KEY] = session;
  for (const fn of [...listeners()]) {
    fn(session);
  }
}

export function subscribeWorkerSession(listener: SessionListener): () => void {
  const set = listeners();
  set.add(listener);
  return () => {
    set.delete(listener);
  };
}

export function getActiveWorkerSession(): WorkerSession | undefined {
  return (globalThis as GlobalBox)[KEY];
}

export function getActiveNetwork(): NetworkLike {
  const session = getActiveWorkerSession();
  if (session === undefined) {
    throw new Error(
      "No active @pactbox/test worker lease. Make sure the test runner plugin (@pactbox/vitest or @pactbox/rstest) is configured.",
    );
  }
  return session.network;
}
