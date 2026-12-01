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
export class Session {
  #worker = start();
  #next = 0;
  #disposed = false;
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
        this.#restart(reply.stopped);
        waiting.reject(new SessionStopped(reply.stopped));
      } else {
        waiting.resolve(reply.result);
      }
    };
    active.onerror = (event: ErrorEvent) => {
      if (this.#disposed || this.#worker !== active) return;
      const msg = event.message ? `session worker error: ${event.message}` : "session worker error";
      this.#restart(msg);
    };
    active.onmessageerror = () => {
      if (this.#disposed || this.#worker !== active) return;
      this.#restart("session worker sent an unreadable message");
    };
  }

  #restart(reason = "the session restarted"): void {
    this.#worker.terminate();
    for (const waiting of this.#waiting.values()) waiting.reject(new SessionStopped(reason));
    this.#waiting.clear();
    if (this.#disposed) return;
    this.#worker = start();
    this.#listen();
    void this.call("setFiles", [this.#files]).catch(() => {});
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
    const id = this.#next++;
    return new Promise<Result<M>>((resolve, reject) => {
      this.#waiting.set(id, { resolve: resolve as (value: unknown) => void, reject, progress });
      this.#worker.postMessage({ id, method, params });
    });
  }

  /** Stops whatever is running: the worker is replaced, the files kept. */
  stop(): void {
    if (this.#disposed) return;
    this.#restart("the session stopped");
  }

  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    this.#worker.terminate();
    for (const waiting of this.#waiting.values()) {
      waiting.reject(new SessionStopped("the session was disposed"));
    }
    this.#waiting.clear();
  }
}
