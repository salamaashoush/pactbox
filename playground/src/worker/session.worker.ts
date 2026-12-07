/**
 * A REPL session in a worker: the page's files, script runs and evaluated
 * forms, the static check, the formatter, the builtin docs, and deploys of
 * the files' project to an in-browser network that lives as long as the
 * worker. A call that traps closes the worker, since the instance is
 * unusable after a trap, and the page starts another.
 */
import { serveSession } from "@barqjs/primitives/worker";

import type { Method, Params, SessionApi } from "../pact/protocol.ts";
import type { ToolchainCallRequest } from "../pact/wasm.ts";

let takePanic: (() => string | null) | undefined;

serveSession(
  async (): Promise<SessionApi> => {
    const wasm = await import("../pact/wasm.ts");
    takePanic = wasm.takePanic;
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
      version,
    } = wasm;

    const p = new Playground();

    /** Operational errors from Rust become `{ error }` for the page; traps still propagate. */
    function orError<T>(f: () => T): T | { error: string } {
      try {
        return f();
      } catch (error) {
        if (error instanceof PactToolboxError) return { error: error.message };
        throw error;
      }
    }

    /** Operational errors during runs become a failed run instead of crashing the worker network. */
    function orRunError<T>(f: () => T): T {
      try {
        return f();
      } catch (error) {
        if (error instanceof PactToolboxError) {
          return { ok: false, output: [], error: error.message, errorSpan: null, tests: [], coverage: [] } as T;
        }
        throw error;
      }
    }

    /** An operational error answered as `fallback`, a trap left to propagate. */
    function or<T>(fallback: T, f: () => T): T {
      try {
        return f();
      } catch (error) {
        if (error instanceof PactToolboxError) return fallback;
        throw error;
      }
    }

    const api = {
      setFiles(files) {
        const keep = new Set(Object.keys(files));
        for (const path of p.files()) {
          if (!keep.has(path)) p.removeFile(path);
        }
        for (const [path, text] of Object.entries(files)) p.setFile(path, text);
        return null;
      },
      runScript: (path) => orRunError(() => p.runScript(path)),
      runUnit: (path, line) => orRunError(() => p.runUnit(path, line)),
      eval: (code) => orRunError(() => p.eval(code)),
      reset() {
        p.reset();
        return null;
      },
      check: (path, text) => or([], () => p.check(path, text)),
      format(text, repl, width) {
        try {
          return format(text, repl, width);
        } catch (error) {
          if (error instanceof PactToolboxError) return { error: error.message, line: 0, col: 0 };
          throw error;
        }
      },
      listTests: (path, text) => or([], () => listTests(path, text)),
      isIncomplete: (code) => isIncomplete(code),
      keygen: () =>
        orError(() => {
          const k = keygen();
          return { public: k.publicKey, secret: k.secretKey };
        }),
      builtinDoc: (name) => or(null, () => builtinDoc(name)),
      builtinPages: () => builtinPages(),
      version: () => version(),
      deployBegin: (network) => orError(() => p.deployBegin(network)),
      deployAnswer: (answer) => orError(() => p.deployAnswer(answer)),
      setSignerKeys(keys) {
        p.setSignerKeys(keys);
        return null;
      },
      remoteDeployBegin: (...args) => orError(() => p.remoteDeployBegin(...args)),
      remoteDeployAnswer: (...args) => orError(() => p.remoteDeployAnswer(...args)),
      surfaceFromSource: (...args) => orError(() => p.surfaceFromSource(...args)),
      buildRemoteCall: (request, code, networkId, nowMs, deps) =>
        orError(() =>
          p.buildRemoteCall(request as ToolchainCallRequest, code, networkId, nowMs, deps),
        ),
      shownResult: (json) => orError(() => p.shownResult(json)),
      verifySigned: (command, signed) => orError(() => p.verifySigned(command, signed)),
      networks: () => networks(),
      fund: (...args) => orError(() => p.fund(...args)),
      sumDecimals: (values) => sumDecimals(values),
      submit: (command, signed) => orError(() => p.submit(command, signed)),
      deploySetup: () => orError(() => p.deploySetup()),
      devAccounts: () => orError(() => p.devAccounts()),
      scaffold: (name) => orError(() => scaffold(name)),
      scaffoldWith: (name, options) => orError(() => scaffoldWith(name, options)),
      codegen: (options) => orError(() => p.codegen(options ?? {})),
      plan: (network) => orError(() => p.plan(network)),
      resetNetwork() {
        p.resetNetwork();
        return null;
      },
      setPostQuantum(on) {
        p.setPostQuantum(on);
        return null;
      },
      exportChainState: () => orError(() => p.exportChainState()),
      importChainState: (state) => orError(() => p.importChainState(state)),
      local: (request, preflight) => orError(() => p.local(request, preflight)),
      localRaw: (chain, body, preflight, skipSignatures) =>
        orError(() => p.localRaw(chain, body, preflight, skipSignatures)),
      sendRaw: (chain, body) => orError(() => p.sendRaw(chain, body)),
      spvRaw: (chain, body) => orError(() => p.spvRaw(chain, body)),
      projectMeta: () => orError(() => p.projectMeta()),
      poll: (chain, keys) => orError(() => p.poll(chain, keys)),
      testLease: (worker, nowMs) => orError(() => p.testLease(worker, nowMs)),
      testRequest: (worker, method, path, body, nowMs) =>
        orError(() => p.testRequest(worker, method, path, body, nowMs)),
      modules: (chain) => orError(() => p.modules(chain)),
      describe: (chain, name) => orError(() => p.describe(chain, name) ?? { absent: true }),
      surface: (chain, name) => orError(() => p.surface(chain, name)),
      call: (request) => orError(() => p.call(request as ToolchainCallRequest)),
      build: (request) => orError(() => p.call({ ...request, mode: "build" } as ToolchainCallRequest)),
      outline: (text) => or([], () => outline(text)),
      rows: (...args) => orError(() => p.rows(...args)),
    } satisfies { [M in Method]: (...args: Params<M>) => unknown };
    // The bindings' own types describe the same JSON as the protocol's.
    return api as unknown as SessionApi;
  },
  { fatal: (error) => takePanic?.() ?? String(error) },
);
