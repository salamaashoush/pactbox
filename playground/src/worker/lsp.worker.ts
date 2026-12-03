/// <reference lib="webworker" />
/**
 * The Pact language server in a worker: standard LSP JSON-RPC, one message
 * per `postMessage`, as a string each way, so any LSP client with a
 * `postMessage` transport talks to it.
 *
 * Messages that arrive while the WASM module is still instantiating are
 * queued synchronously so startup `initialize` requests are never dropped.
 */
declare const self: DedicatedWorkerGlobalScope;

import { isCompileTarget } from "../pact/target.ts";

const QUIET_MS = 150;

function normalizeIncoming(data: unknown): { text: string; flushNow: boolean } {
  if (typeof data === "object" && data !== null && "type" in data) {
    const msg = data as { type?: unknown; target?: unknown };
    if (msg.type === "setTarget" && isCompileTarget(msg.target)) {
      return {
        text: JSON.stringify({
          jsonrpc: "2.0",
          method: "workspace/didChangeConfiguration",
          params: { settings: { pact: { target: msg.target } } },
        }),
        flushNow: true,
      };
    }
  }
  const text = typeof data === "string" ? data : JSON.stringify(data);
  const flushNow = text.includes('"workspace/didChangeConfiguration"');
  return { text, flushNow };
}

const queued: unknown[] = [];
let dispatch: ((data: unknown) => void) | undefined;
let closed = false;

self.onmessage = (event: MessageEvent<unknown>) => {
  if (closed) return;
  if (dispatch === undefined) {
    queued.push(event.data);
  } else {
    dispatch(event.data);
  }
};

function stopWorker(message: string): void {
  if (closed) return;
  closed = true;
  self.postMessage(
    JSON.stringify({ jsonrpc: "2.0", method: "window/showMessage", params: { type: 1, message } }),
  );
  self.postMessage(JSON.stringify({ jsonrpc: "2.0", method: "$/pact/stopped", params: { message } }));
  self.close();
}

void import("../pact/wasm.ts")
  .then(({ LanguageServer, takePanic }) => {
    if (closed) return;
    const server = new LanguageServer();
    let idleTimer: ReturnType<typeof setTimeout> | undefined;

    function emit(messages: readonly unknown[]): void {
      for (const message of messages) {
        self.postMessage(JSON.stringify(message));
      }
    }

    function idle(): void {
      idleTimer = undefined;
      if (closed) return;
      run(() => emit(server.idle()));
    }

    /** A trap leaves the instance unusable: say why, then stop, and the page starts a new worker. */
    function run(step: () => void): void {
      if (closed) return;
      try {
        step();
      } catch (error) {
        if (idleTimer !== undefined) clearTimeout(idleTimer);
        queued.length = 0;
        const msg = takePanic() ?? String(error);
        try {
          server.free();
        } catch {
          // Instance may already be poisoned after a WASM trap.
        }
        stopWorker(msg);
      }
    }

    dispatch = (data: unknown) => {
      if (closed) return;
      const { text, flushNow } = normalizeIncoming(data);
      run(() => emit(server.handle(text)));
      if (closed) return;
      if (idleTimer !== undefined) clearTimeout(idleTimer);
      if (flushNow) {
        idle();
      } else {
        idleTimer = setTimeout(idle, QUIET_MS);
      }
    };

    for (const data of queued.splice(0)) {
      if (closed) break;
      dispatch(data);
    }
  })
  .catch((error: unknown) => {
    stopWorker(`Failed to start Pact language server: ${error instanceof Error ? error.message : String(error)}`);
  });

export {};
