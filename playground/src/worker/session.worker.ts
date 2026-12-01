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
let closed = false;

self.onmessage = (event: MessageEvent<SessionRequest>) => {
  if (closed) return;
  if (dispatch === undefined) {
    queued.push(event.data);
  } else {
    dispatch(event.data);
  }
};

void import("../pact/wasm.ts")
  .then((wasm) => {
    if (closed) return;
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
      scaffoldWith,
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

    /** Operational errors during script/eval runs become a failed RunResult instead of crashing the worker network. */
    function orRunError<T>(f: () => T): T {
      try {
        return f();
      } catch (error) {
        if (error instanceof PactToolboxError) {
          return { ok: false, output: [], error: error.message, errorSpan: null, tests: [] } as T;
        }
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
          return orRunError(() => p.runScript(request.params[0]));
        case "runUnit":
          return orRunError(() => p.runUnit(request.params[0], request.params[1]));
        case "eval":
          return orRunError(() => p.eval(request.params[0]));
        case "reset":
          p.reset();
          return null;
        case "check":
          try {
            return p.check(request.params[0], request.params[1]);
          } catch (error) {
            if (error instanceof PactToolboxError) return [];
            throw error;
          }
        case "format":
          try {
            return format(request.params[0], request.params[1], request.params[2]);
          } catch (error) {
            if (error instanceof PactToolboxError) return { error: error.message, line: 0, col: 0 };
            throw error;
          }
        case "listTests":
          try {
            return listTests(request.params[0], request.params[1]);
          } catch (error) {
            if (error instanceof PactToolboxError) return [];
            throw error;
          }
        case "isIncomplete":
          return isIncomplete(request.params[0]);
        case "keygen":
          return orError(() => {
            const k = keygen();
            return { public: k.publicKey, secret: k.secretKey };
          });
        case "builtinDoc":
          try {
            return builtinDoc(request.params[0]);
          } catch (error) {
            if (error instanceof PactToolboxError) return null;
            throw error;
          }
        case "builtinPages":
          return builtinPages();
        case "version":
          return version();
        case "deployBegin":
          return orError(() => p.deployBegin(request.params[0]));
        case "deployAnswer":
          return orError(() => p.deployAnswer(request.params[0]));
        case "setSignerKeys":
          p.setSignerKeys(request.params[0]);
          return null;
        case "remoteDeployBegin":
          return orError(() => p.remoteDeployBegin(...request.params));
        case "remoteDeployAnswer":
          return orError(() => p.remoteDeployAnswer(...request.params));
        case "surfaceFromSource":
          return orError(() => p.surfaceFromSource(...request.params));
        case "buildRemoteCall":
          return orError(() =>
            p.buildRemoteCall(
              request.params[0] as ToolchainCallRequest,
              request.params[1],
              request.params[2],
              request.params[3],
              request.params[4],
            ),
          );
        case "shownResult":
          return orError(() => p.shownResult(request.params[0]));
        case "verifyQuicksign":
          return orError(() => p.verifyQuicksign(request.params[0], request.params[1]));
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
        case "scaffoldWith":
          return orError(() => scaffoldWith(request.params[0], request.params[1]));
        case "codegen":
          return orError(() => p.codegen(request.params[0] ?? {}));
        case "plan":
          return orError(() => p.plan(request.params[0]));
        case "resetNetwork":
          p.resetNetwork();
          return null;
        case "exportChainState":
          return orError(() => p.exportChainState());
        case "importChainState":
          return orError(() => p.importChainState(request.params[0]));
        case "local":
          return orError(() => p.local(request.params[0], request.params[1]));
        case "localRaw":
          return orError(() =>
            p.localRaw(request.params[0], request.params[1], request.params[2], request.params[3]),
          );
        case "sendRaw":
          return orError(() => p.sendRaw(request.params[0], request.params[1]));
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
          try {
            return outline(request.params[0]);
          } catch (error) {
            if (error instanceof PactToolboxError) return [];
            throw error;
          }
        case "rows":
          return orError(() => p.rows(...request.params));
      }
    }

    dispatch = (request: SessionRequest) => {
      if (closed) return;
      try {
        self.postMessage({ id: request.id, result: answer(request) });
      } catch (error) {
        closed = true;
        queued.length = 0;
        const msg = takePanic() ?? String(error);
        try {
          playground.free();
        } catch {
          // Instance may already be poisoned after a WASM trap.
        }
        self.postMessage({ id: request.id, stopped: msg });
        self.close();
      }
    };

    for (const request of queued.splice(0)) {
      if (closed) break;
      dispatch(request);
    }
  })
  .catch((error: unknown) => {
    closed = true;
    const stopped = `Failed to start Pact session worker: ${error instanceof Error ? error.message : String(error)}`;
    for (const request of queued.splice(0)) {
      self.postMessage({ id: request.id, stopped });
    }
    self.close();
  });
