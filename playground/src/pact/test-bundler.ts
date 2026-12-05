import * as esbuild from "esbuild-wasm/esm/browser.js";
import esbuildWasmUrl from "esbuild-wasm/esbuild.wasm?url";

import type { Files } from "./protocol.ts";

let initPromise: Promise<void> | undefined;

interface GlobalEsbuildState {
  __PACT_ESBUILD_STOP__?: () => Promise<void> | void;
}

function stopPreviousEsbuild(): void {
  const g = globalThis as GlobalEsbuildState;
  const prevStop = g.__PACT_ESBUILD_STOP__;
  g.__PACT_ESBUILD_STOP__ = undefined;
  if (prevStop !== undefined) {
    try {
      void prevStop();
    } catch {
      // Ignore stop errors from an already-stopped esbuild worker.
    }
  }
}

/** Stops the `esbuild-wasm` worker, so HMR reloads and page unload never leak it. */
export function disposeTestBundler(): void {
  initPromise = undefined;
  stopPreviousEsbuild();
}

function ensureEsbuild(): Promise<void> {
  if (initPromise === undefined) {
    stopPreviousEsbuild();
    const g = globalThis as GlobalEsbuildState;
    initPromise = esbuild
      .initialize({
        wasmURL: esbuildWasmUrl,
        worker: true,
      })
      .then(() => {
        g.__PACT_ESBUILD_STOP__ = () => esbuild.stop();
      })
      .catch((err) => {
        initPromise = undefined;
        throw err;
      });
  }
  return initPromise;
}

if (import.meta.hot) {
  import.meta.hot.dispose(() => {
    disposeTestBundler();
  });
}

function normalizePath(path: string): string {
  const parts = path.split("/");
  const out: string[] = [];
  for (const part of parts) {
    if (!part || part === ".") continue;
    if (part === "..") out.pop();
    else out.push(part);
  }
  return out.join("/");
}

function resolveWorkspaceFile(files: Files, fromPath: string, specifier: string): string | null {
  const baseDir = fromPath.includes("/") ? fromPath.slice(0, fromPath.lastIndexOf("/")) : "";
  const raw = specifier.startsWith("/") ? specifier.slice(1) : `${baseDir}/${specifier}`;
  const clean = normalizePath(raw);

  const candidates = [clean];
  if (clean.endsWith(".js")) {
    const stem = clean.slice(0, -3);
    candidates.push(`${stem}.ts`, `${stem}.tsx`, `${stem}.jsx`);
  } else if (clean.endsWith(".jsx")) {
    candidates.push(`${clean.slice(0, -4)}.tsx`);
  } else {
    candidates.push(
      `${clean}.ts`,
      `${clean}.tsx`,
      `${clean}.js`,
      `${clean}.jsx`,
      `${clean}.json`,
      `${clean}.css`,
      `${clean}/index.ts`,
      `${clean}/index.tsx`,
      `${clean}/index.js`,
    );
  }

  for (const candidate of candidates) {
    if (candidate in files) return candidate;
  }
  return null;
}

function loaderFor(path: string): esbuild.Loader {
  if (path.endsWith(".tsx")) return "tsx";
  if (path.endsWith(".ts") || path.endsWith(".mts")) return "ts";
  if (path.endsWith(".jsx")) return "jsx";
  if (path.endsWith(".json")) return "json";
  if (path.endsWith(".css")) return "css";
  return "js";
}

export type BundleOutcome =
  | { readonly ok: true; readonly js: string; readonly css: string }
  | { readonly ok: false; readonly error: string };

const TS_TEST_HARNESS_BRIDGE = `
  const h = globalThis.__PACT_TS_TEST_HARNESS__;
  export const { describe, it, test, expect, beforeAll, afterAll, beforeEach, afterEach } = h;
`;

const TS_TEST_RUNTIME_BRIDGE = `
  const m = globalThis.__PACT_TS_TEST_RUNTIME__;
  export const {
    accounts, createClient, CommandRefused, HttpError, NetworkError, PactFailure,
    PactToolboxError, SignatureError, Throttled, Timeout, ValueError, WalletError,
    defineInterface, defineModule, network, onDeployed, addSignatures, combineSigs,
    decodePayload, hash, isSigned, keygen, publicKey, quicksignRequest,
    quicksignResponse, readSigData, sigData, signWithKey, Transaction, capability,
    cont, exec, decimal, resolveRef, time
  } = m;
`;

/**
 * Bundles a workspace TypeScript/JavaScript test file (`*.test.ts`, `*.spec.ts`)
 * into executable ESM so the Playground Test Explorer can run Vitest / Rstest
 * contract tests directly against the in-browser Chainweb devnet.
 */
export async function bundleTsTest(files: Files, testPath: string): Promise<BundleOutcome> {
  try {
    await ensureEsbuild();
    const plugin: esbuild.Plugin = {
      name: "pact-playground-ts-test",
      setup(build) {
        build.onResolve({ filter: /.*/ }, (args) => {
          if (args.path === testPath || args.path in files) {
            return { path: args.path, namespace: "vfs" };
          }
          if (
            args.path === "@pact-toolbox/vitest" ||
            args.path === "@pact-toolbox/rstest" ||
            args.path === "vitest" ||
            args.path === "@rstest/core"
          ) {
            return { path: args.path, namespace: "ts-test-harness" };
          }
          if (args.path === "@pact-toolbox/node" || args.path === "@pact-toolbox/wasm") {
            return { path: args.path, namespace: "ts-test-runtime" };
          }
          if (args.path.startsWith(".") || args.path.startsWith("/")) {
            const importer = args.importer || testPath;
            const resolved = resolveWorkspaceFile(files, importer, args.path);
            if (resolved !== null) {
              return { path: resolved, namespace: "vfs" };
            }
            return {
              errors: [{ text: `Cannot resolve "${args.path}" from "${importer}"` }],
            };
          }
          return { path: `https://esm.sh/${args.path}`, external: true };
        });

        build.onLoad({ filter: /.*/, namespace: "ts-test-harness" }, () => ({
          contents: TS_TEST_HARNESS_BRIDGE,
          loader: "js",
        }));

        build.onLoad({ filter: /.*/, namespace: "ts-test-runtime" }, () => ({
          contents: TS_TEST_RUNTIME_BRIDGE,
          loader: "js",
        }));

        build.onLoad({ filter: /.*/, namespace: "vfs" }, (args) => {
          const text = files[args.path];
          if (text === undefined) {
            return { errors: [{ text: `Missing file in workspace: ${args.path}` }] };
          }
          return {
            contents: text,
            loader: loaderFor(args.path),
            resolveDir: "/",
          };
        });
      },
    };

    const result = await esbuild.build({
      entryPoints: [testPath],
      bundle: true,
      write: false,
      format: "esm",
      target: "es2022",
      plugins: [plugin],
    });
    const js = result.outputFiles.find((f) => f.path.endsWith(".js"))?.text ?? result.outputFiles[0]?.text ?? "";
    return { ok: true, js, css: "" };
  } catch (err) {
    return {
      ok: false,
      error: err instanceof Error ? err.message : String(err),
    };
  }
}
