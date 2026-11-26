/// <reference lib="webworker" />
/**
 * A REPL session in a worker: the page's files, script runs and evaluated
 * forms, the static check, the formatter and the builtin docs. Each request
 * is `{ id, method, params }` and each answer `{ id, result }`; a call that
 * traps answers `{ id, stopped }` and the worker closes, since the instance
 * is unusable after a trap.
 */
import init, {
  Playground,
  builtinDoc,
  builtinPages,
  format,
  isIncomplete,
  keygen,
  listTests,
  takePanic,
  version,
} from "../wasm/kda_pact_wasm.js";

import type { SessionRequest } from "../pact/protocol.ts";

declare const self: DedicatedWorkerGlobalScope;

let playground: Playground | undefined;
const pending: SessionRequest[] = [];

function answer(request: SessionRequest): unknown {
  const p = playground!;
  switch (request.method) {
    case "setFiles": {
      const [files] = request.params;
      const keep = new Set(Object.keys(files));
      for (const path of JSON.parse(p.files()) as string[]) {
        if (!keep.has(path)) p.removeFile(path);
      }
      for (const [path, text] of Object.entries(files)) p.setFile(path, text);
      return null;
    }
    case "runScript":
      return JSON.parse(p.runScript(request.params[0]));
    case "runUnit":
      return JSON.parse(p.runUnit(request.params[0], request.params[1]));
    case "eval":
      return JSON.parse(p.eval(request.params[0]));
    case "reset":
      p.reset();
      return null;
    case "check":
      return JSON.parse(p.check(request.params[0], request.params[1]));
    case "format":
      return JSON.parse(format(request.params[0], request.params[1], request.params[2]));
    case "listTests":
      return JSON.parse(listTests(request.params[0], request.params[1]));
    case "isIncomplete":
      return isIncomplete(request.params[0]);
    case "keygen":
      return JSON.parse(keygen());
    case "builtinDoc":
      return builtinDoc(request.params[0]) ?? null;
    case "builtinPages":
      return JSON.parse(builtinPages());
    case "version":
      return version();
  }
}

function handle(request: SessionRequest): void {
  try {
    self.postMessage({ id: request.id, result: answer(request) });
  } catch (error) {
    self.postMessage({ id: request.id, stopped: takePanic() ?? String(error) });
    self.close();
  }
}

self.onmessage = (event: MessageEvent<SessionRequest>) => {
  if (playground === undefined) pending.push(event.data);
  else handle(event.data);
};

void init().then(() => {
  playground = new Playground();
  for (const request of pending.splice(0)) handle(request);
});
