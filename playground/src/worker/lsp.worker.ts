/// <reference lib="webworker" />
/**
 * The Pact language server in a worker: standard LSP JSON-RPC, one message
 * per `postMessage`, as a string each way, so any LSP client with a
 * `postMessage` transport talks to it.
 *
 * The server runs one message at a time on this thread. Diagnostics are
 * computed once edits pause, as the native server debounces them.
 */
import init, { LanguageServer, takePanic } from "../wasm/kda_pact_wasm.js";

declare const self: DedicatedWorkerGlobalScope;

const QUIET_MS = 150;

let server: LanguageServer | undefined;
const pending: string[] = [];
let idleTimer: ReturnType<typeof setTimeout> | undefined;

function emit(messages: string): void {
  for (const message of JSON.parse(messages) as unknown[]) {
    self.postMessage(JSON.stringify(message));
  }
}

function idle(): void {
  idleTimer = undefined;
  run(() => emit(server!.idle()));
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

function handle(text: string): void {
  run(() => emit(server!.handle(text)));
  if (idleTimer !== undefined) clearTimeout(idleTimer);
  idleTimer = setTimeout(idle, QUIET_MS);
}

self.onmessage = (event: MessageEvent<string>) => {
  const text = typeof event.data === "string" ? event.data : JSON.stringify(event.data);
  if (server === undefined) pending.push(text);
  else handle(text);
};

void init().then(() => {
  server = new LanguageServer();
  for (const text of pending.splice(0)) handle(text);
});
