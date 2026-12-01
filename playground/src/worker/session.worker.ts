/// <reference lib="webworker" />
/**
 * A REPL session in a worker: the page's files, script runs and evaluated
 * forms, the static check, the formatter, the builtin docs, and deploys of
 * the files' project to an in-browser network that lives as long as the
 * worker. Each request is `{ id, method, params }` and each answer
 * `{ id, result }`; a call that traps answers `{ id, stopped }` and the
 * worker closes, since the instance is unusable after a trap.
 *
 * Messages that arrive while WASM is instantiating are queued synchronously
 * so initial boot requests are never dropped.
 */
import type { ToolchainCallRequest } from "../pact/wasm.ts";
import type { SessionRequest } from "../pact/protocol.ts";

declare const self: DedicatedWorkerGlobalScope;

const queued: SessionRequest[] = [];
let dispatch: ((request: SessionRequest) => void) | undefined;

self.onmessage = (event: MessageEvent<SessionRequest>) => {
  if (dispatch === undefined) {
    queued.push(event.data);
  } else {
    dispatch(event.data);
  }
};

void import("../pact/wasm.ts").then((wasm) => {
  const {
    PactToolboxError,
    Playground,
    builtinDoc,
    builtinPages,
    format,
    isIncomplete,
    keygen,
    listTests,
    networks,
    outline,
    scaffold,
    sumDecimals,
    takePanic,
    version,
  } = wasm;

  const playground = new Playground();

  /** Operational errors from Rust become `{ error }` for the page's protocol; traps still propagate. */
  function orError<T>(f: () => T): T | { error: string } {
    try {
      return f();
    } catch (error) {
      if (error instanceof PactToolboxError) return { error: error.message };
      throw error;
    }
  }

  function answer(request: SessionRequest): unknown {
    const p = playground;
    switch (request.method) {
      case "setFiles": {
        const [files] = request.params;
        const keep = new Set(Object.keys(files));
        for (const path of p.files()) {
          if (!keep.has(path)) p.removeFile(path);
        }
        for (const [path, text] of Object.entries(files)) p.setFile(path, text);
        return null;
      }
      case "runScript":
        return p.runScript(request.params[0]);
      case "runUnit":
        return p.runUnit(request.params[0], request.params[1]);
      case "eval":
        return p.eval(request.params[0]);
      case "reset":
        p.reset();
        return null;
      case "check":
        return p.check(request.params[0], request.params[1]);
      case "format":
        return format(request.params[0], request.params[1], request.params[2]);
      case "listTests":
        return listTests(request.params[0], request.params[1]);
      case "isIncomplete":
        return isIncomplete(request.params[0]);
      case "keygen":
        return orError(() => {
          const k = keygen();
          return { public: k.publicKey, secret: k.secretKey };
        });
      case "builtinDoc":
        return builtinDoc(request.params[0]);
      case "builtinPages":
        return builtinPages();
      case "version":
        return version();
      case "deployBegin":
        return orError(() => p.deployBegin(request.params[0]));
      case "deployAnswer":
        return orError(() => p.deployAnswer(request.params[0]));
      case "networks":
        return networks();
      case "fund":
        return orError(() => p.fund(...request.params));
      case "sumDecimals":
        return sumDecimals(request.params[0]);
      case "submit":
        return orError(() => p.submit(request.params[0], request.params[1]));
      case "deploySetup":
        return orError(() => p.deploySetup());
      case "devAccounts":
        return orError(() => p.devAccounts());
      case "scaffold":
        return orError(() => scaffold(request.params[0]));
      case "plan":
        return orError(() => p.plan(request.params[0]));
      case "resetNetwork":
        p.resetNetwork();
        return null;
      case "local":
        return orError(() => p.local(request.params[0], request.params[1]));
      case "poll":
        return orError(() => p.poll(request.params[0], request.params[1]));
      case "modules":
        return orError(() => p.modules(request.params[0]));
      case "describe":
        return orError(() => p.describe(request.params[0], request.params[1]) ?? { absent: true });
      case "surface":
        return orError(() => p.surface(request.params[0], request.params[1]));
      case "call":
        return orError(() => p.call(request.params[0] as ToolchainCallRequest));
      case "build":
        return orError(() => p.call({ ...request.params[0], mode: "build" }));
      case "outline":
        return outline(request.params[0]);
      case "rows":
        return orError(() => p.rows(...request.params));
    }
  }

  dispatch = (request: SessionRequest) => {
    try {
      self.postMessage({ id: request.id, result: answer(request) });
    } catch (error) {
      self.postMessage({ id: request.id, stopped: takePanic() ?? String(error) });
      self.close();
    }
  };

  for (const request of queued.splice(0)) {
    dispatch(request);
  }
});
