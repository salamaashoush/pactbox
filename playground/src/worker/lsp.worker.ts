/// <reference lib="webworker" />
/**
 * The Pact language server in a worker: standard LSP JSON-RPC, one message
 * per `postMessage`, as a string each way, so any LSP client with a
 * `postMessage` transport talks to it.
 *
 * The server runs one message at a time on this thread. Diagnostics are
 * computed once edits pause, as the native server debounces them.
 */
import { LanguageServer, takePanic } from "../pact/wasm.ts";

declare const self: DedicatedWorkerGlobalScope;

const QUIET_MS = 150;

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

self.onmessage = (event: MessageEvent<string>) => {
  const text = typeof event.data === "string" ? event.data : JSON.stringify(event.data);
  run(() => emit(server.handle(text)));
  if (idleTimer !== undefined) clearTimeout(idleTimer);
  idleTimer = setTimeout(idle, QUIET_MS);
};
