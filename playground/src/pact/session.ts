import type { Files, Method, Params, Result, SessionReply } from "./protocol.ts";

/** Why a call did not answer: the session trapped and was started again. */
export class SessionStopped extends Error {}

function start(): Worker {
  return new Worker(new URL("../worker/session.worker.ts", import.meta.url), { type: "module" });
}

/**
 * The page's side of the session worker. A call that traps (nesting past
 * the browser's stack, say) rejects with `SessionStopped`; the worker is
 * replaced and handed the files again, and the REPL state starts over.
 */
const MAX_AUTO_RESTARTS = 3;

export class Session {
  #worker: Worker | undefined = start();
  #next = 0;
  #disposed = false;
  #consecutiveFailures = 0;
  #waiting = new Map<
    number,
    {
      resolve: (value: unknown) => void;
      reject: (error: Error) => void;
      progress?: (value: unknown) => void;
    }
  >();
  #files: Files = {};

  constructor() {
    this.#listen();
  }

  #listen(): void {
    const active = this.#worker;
    if (active === undefined) return;
    active.onmessage = (event: MessageEvent<SessionReply>) => {
      if (this.#disposed || this.#worker !== active) return;
      const reply = event.data;
      const waiting = this.#waiting.get(reply.id);
      if (waiting === undefined) return;
      if ("progress" in reply) {
        waiting.progress?.(reply.progress);
        return;
      }
      this.#waiting.delete(reply.id);
      if ("stopped" in reply) {
        this.#consecutiveFailures += 1;
        waiting.reject(new SessionStopped(reply.stopped));
        this.#restart(reply.stopped, this.#consecutiveFailures < MAX_AUTO_RESTARTS);
      } else {
        this.#consecutiveFailures = 0;
        waiting.resolve(reply.result);
      }
    };
    active.onerror = (event: ErrorEvent) => {
      if (this.#disposed || this.#worker !== active) return;
      const msg = event.message ? `session worker error: ${event.message}` : "session worker error";
      this.#consecutiveFailures += 1;
      this.#restart(msg, this.#consecutiveFailures < MAX_AUTO_RESTARTS);
    };
    active.onmessageerror = () => {
      if (this.#disposed || this.#worker !== active) return;
      this.#consecutiveFailures += 1;
      this.#restart("session worker sent an unreadable message", this.#consecutiveFailures < MAX_AUTO_RESTARTS);
    };
  }

  #restart(reason = "the session restarted", respawn = true): void {
    this.#worker?.terminate();
    this.#worker = undefined;
    for (const waiting of this.#waiting.values()) waiting.reject(new SessionStopped(reason));
    this.#waiting.clear();
    if (this.#disposed || !respawn) return;
    this.#worker = start();
    this.#listen();
    if (Object.keys(this.#files).length > 0) {
      void this.call("setFiles", [this.#files]).catch(() => {});
    }
  }

  /** `progress` hears what the call reports before it answers: a deploy's steps as they land. */
  call<M extends Method>(
    method: M,
    params: Params<M>,
    progress?: (value: unknown) => void,
  ): Promise<Result<M>> {
    if (this.#disposed) {
      return Promise.reject(new SessionStopped("the session was disposed"));
    }
    if (method === "setFiles") this.#files = { ...(params as Params<"setFiles">)[0] };
    if (this.#worker === undefined) {
      this.#consecutiveFailures = 0;
      this.#worker = start();
      this.#listen();
    }
    const id = this.#next++;
    const target = this.#worker;
    return new Promise<Result<M>>((resolve, reject) => {
      this.#waiting.set(id, { resolve: resolve as (value: unknown) => void, reject, progress });
      target.postMessage({ id, method, params });
    });
  }

  /** Stops whatever is running: the worker is replaced, the files kept. */
  stop(): void {
    if (this.#disposed) return;
    this.#consecutiveFailures = 0;
    this.#restart("the session stopped", true);
  }

  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    this.#worker?.terminate();
    this.#worker = undefined;
    for (const waiting of this.#waiting.values()) {
      waiting.reject(new SessionStopped("the session was disposed"));
    }
    this.#waiting.clear();
  }
}
