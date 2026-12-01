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

const QUIET_MS = 150;

const queued: unknown[] = [];
let dispatch: ((data: unknown) => void) | undefined;

self.onmessage = (event: MessageEvent<unknown>) => {
  if (dispatch === undefined) {
    queued.push(event.data);
  } else {
    dispatch(event.data);
  }
};

void import("../pact/wasm.ts").then(({ LanguageServer, takePanic }) => {
  const server = new LanguageServer();
  let idleTimer: ReturnType<typeof setTimeout> | undefined;

  function emit(messages: readonly unknown[]): void {
    for (const message of messages) {
      self.postMessage(JSON.stringify(message));
    }
  }

  function idle(): void {
    idleTimer = undefined;
    run(() => emit(server.idle()));
  }

  /** A trap leaves the instance unusable: say why, then stop, and the page starts a new worker. */
  function run(step: () => void): void {
    try {
      step();
    } catch (error) {
      const message = takePanic() ?? String(error);
      self.postMessage(
        JSON.stringify({ jsonrpc: "2.0", method: "window/showMessage", params: { type: 1, message } }),
      );
      self.postMessage(JSON.stringify({ jsonrpc: "2.0", method: "$/pact/stopped", params: { message } }));
      self.close();
    }
  }

  dispatch = (data: unknown) => {
    const text = typeof data === "string" ? data : JSON.stringify(data);
    run(() => emit(server.handle(text)));
    if (idleTimer !== undefined) clearTimeout(idleTimer);
    idleTimer = setTimeout(idle, QUIET_MS);
  };

  for (const data of queued.splice(0)) {
    dispatch(data);
  }
});
