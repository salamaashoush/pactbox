/// <reference lib="webworker" />
/**
 * A REPL session in a worker: the page's files, script runs and evaluated
 * forms, the static check, the formatter, the builtin docs, and deploys of
 * the files' project to an in-browser network that lives as long as the
 * worker. Each request is `{ id, method, params }` and each answer
 * `{ id, result }`; a call that traps answers `{ id, stopped }` and the
 * worker closes, since the instance is unusable after a trap.
 */
import {
  builtinDoc,
  builtinPages,
  format,
  init,
  isIncomplete,
  keygen,
  listTests,
  networks,
  outline,
  Playground,
  scaffold,
  sumDecimals,
  takePanic,
  version,
} from "../pact/wasm.ts";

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
      return JSON.parse(
        format(request.params[0], request.params[1], request.params[2]),
      );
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
    case "deployBegin":
      return JSON.parse(p.deployBegin(request.params[0]));
    case "deployAnswer":
      return JSON.parse(p.deployAnswer(request.params[0]));
    case "networks":
      return JSON.parse(networks());
    case "fund":
      return JSON.parse(p.fund(...request.params));
    case "sumDecimals":
      return sumDecimals(JSON.stringify(request.params[0])) ?? null;
    case "submit":
      return JSON.parse(p.submit(request.params[0], request.params[1]));
    case "deploySetup":
      return JSON.parse(p.deploySetup());
    case "devAccounts":
      return JSON.parse(p.devAccounts());
    case "scaffold":
      return JSON.parse(scaffold(request.params[0]));
    case "plan":
      return JSON.parse(p.plan(request.params[0]));
    case "resetNetwork":
      p.resetNetwork();
      return null;
    case "local":
      return JSON.parse(p.local(request.params[0], request.params[1]));
    case "poll":
      return JSON.parse(
        p.poll(request.params[0], JSON.stringify(request.params[1])),
      );
    case "modules":
      return JSON.parse(p.modules(request.params[0]));
    case "describe":
      return JSON.parse(p.describe(request.params[0], request.params[1]));
    case "surface":
      return JSON.parse(p.surface(request.params[0], request.params[1]));
    case "call":
      return JSON.parse(p.call(JSON.stringify(request.params[0])));
    case "build":
      return JSON.parse(
        p.call(JSON.stringify({ ...request.params[0], mode: "build" })),
      );
    case "outline":
      return JSON.parse(outline(request.params[0]));
    case "rows":
      return JSON.parse(p.rows(...request.params));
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
