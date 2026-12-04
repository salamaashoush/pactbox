/**
 * The Pact language server in a worker: standard LSP JSON-RPC, one message
 * per `postMessage`, as a string each way.
 */
import { serveWasmLanguageServer } from "@barqjs/arc-code/worker";

serveWasmLanguageServer({
  name: "Pact language server",
  load: async () => {
    const { LanguageServer, takePanic } = await import("../pact/wasm.ts");
    return { server: new LanguageServer(), panic: takePanic };
  },
  flushOn: ["workspace/didChangeConfiguration"],
});
