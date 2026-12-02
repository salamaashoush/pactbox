import * as esbuild from "esbuild-wasm/esm/browser.js";
import esbuildWasmUrl from "esbuild-wasm/esbuild.wasm?url";

import type { Files } from "../pact/protocol.ts";

let initPromise: Promise<void> | undefined;
let walletUiBlobUrlPromise: Promise<string> | undefined;
let walletUiBlobUrl: string | undefined;
let reactPkgFilesPromise: Promise<Readonly<Record<string, string>>> | undefined;

function loadReactPkgFiles(): Promise<Readonly<Record<string, string>>> {
  if (reactPkgFilesPromise === undefined) {
    reactPkgFilesPromise = Promise.all([
      import("../../../packages/react/dist/index.js?raw"),
      import("../../../packages/react/dist/context.js?raw"),
      import("../../../packages/react/dist/hooks.js?raw"),
      import("../../../packages/react/dist/components.js?raw"),
    ]).then(([index, context, hooks, components]) => ({
      "index.js": index.default,
      "context.js": context.default,
      "hooks.js": hooks.default,
      "components.js": components.default,
    }));
  }
  return reactPkgFilesPromise;
}

interface GlobalEsbuildState {
  __PACT_ESBUILD_STOP__?: () => Promise<void> | void;
  __PACT_WALLET_UI_BLOB_URL__?: string;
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
  if (g.__PACT_WALLET_UI_BLOB_URL__ !== undefined) {
    try {
      URL.revokeObjectURL(g.__PACT_WALLET_UI_BLOB_URL__);
    } catch {
      // Ignore revoke errors.
    }
    g.__PACT_WALLET_UI_BLOB_URL__ = undefined;
  }
}

/**
 * Stops the `esbuild-wasm` worker and revokes the cached `@pact-toolbox/wallet-ui`
 * module Blob URL so HMR reloads and page unload never leak WASM workers.
 */
export function disposePreviewBundler(): void {
  initPromise = undefined;
  walletUiBlobUrlPromise = undefined;
  if (walletUiBlobUrl !== undefined) {
    try {
      URL.revokeObjectURL(walletUiBlobUrl);
    } catch {
      // Ignore revoke errors.
    }
    walletUiBlobUrl = undefined;
  }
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
    disposePreviewBundler();
  });
}

const SDK_BRIDGES: Readonly<Record<string, string>> = {
  react: `
    const m = window.parent.__PACT_PREVIEW_SDK__.react;
    export default m;
    export const {
      Children, Component, Fragment, Profiler, PureComponent, StrictMode, Suspense,
      act, cache, cloneElement, createContext, createElement, createRef, forwardRef,
      isValidElement, lazy, memo, startTransition, use, useActionState, useCallback,
      useContext, useDebugValue, useDeferredValue, useEffect, useId, useImperativeHandle,
      useInsertionEffect, useLayoutEffect, useMemo, useOptimistic, useReducer, useRef,
      useState, useSyncExternalStore, useTransition, version
    } = m;
  `,
  "react-dom": `
    const m = window.parent.__PACT_PREVIEW_SDK__.reactDom;
    export default m;
    export const { createPortal, flushSync, preconnect, prefetchDNS, preinit, preinitModule, preload, preloadModule, version } = m;
  `,
  "react-dom/client": `
    const m = window.parent.__PACT_PREVIEW_SDK__.reactDomClient;
    export default m;
    export const { createRoot, hydrateRoot } = m;
  `,
  "react/jsx-runtime": `
    const m = window.parent.__PACT_PREVIEW_SDK__.jsxRuntime;
    export default m;
    export const { Fragment, jsx, jsxs } = m;
  `,
  "react/jsx-dev-runtime": `
    const m = window.parent.__PACT_PREVIEW_SDK__.jsxRuntime;
    export default m;
    export const { Fragment, jsx, jsxs } = m;
    export const jsxDEV = m.jsx;
  `,
  "@pact-toolbox/wasm": `
    const m = window.parent.__PACT_PREVIEW_SDK__.wasm;
    export const {
      accounts, createClient, CommandRefused, HttpError, NetworkError, PactFailure,
      PactToolboxError, SignatureError, Throttled, Timeout, ValueError, WalletError,
      defineInterface, defineModule, network, onDeployed, addSignatures, combineSigs,
      decodePayload, hash, isSigned, keygen, publicKey, quicksignRequest,
      quicksignResponse, readSigData, sigData, signWithKey, Transaction, capability,
      cont, exec, decimal, resolveRef, time
    } = m;
  `,
  "@pact-toolbox/wallet": `
    const m = window.parent.__PACT_PREVIEW_SDK__.wallet;
    const wasm = window.parent.__PACT_PREVIEW_SDK__.wasm;
    export const {
      KADENA_ANNOUNCE_PROVIDER_EVENT,
      KADENA_REQUEST_PROVIDER_EVENT,
      SignatureError,
      WalletError,
      WalletEvents,
      applyQuicksignResponse,
      keypairWallet,
      makeSignatureError,
      makeWalletError,
      resolveRuntime,
      verifySignedCommands,
    } = m;
    export class WalletRegistry extends m.WalletRegistry {
      constructor(wallets = [], options = {}) {
        super(wallets, { runtime: wasm, targetWindow: window, ...options });
      }
    }
    export const announceKadenaProvider = (detail, opts = {}) =>
      m.announceKadenaProvider(detail, { targetWindow: window, ...opts });
    export const discoverKadenaProviders = (cb, win = window) =>
      m.discoverKadenaProviders(cb, win);
    export const providerToWallet = (detail, opts = {}) =>
      m.providerToWallet(detail, { runtime: wasm, ...opts });
  `,
  "@pact-toolbox/wallet-dev": `
    const m = window.parent.__PACT_PREVIEW_SDK__.walletDev;
    export const {
      PLAYGROUND_WALLET_CHANNEL,
      attachDevWalletBridge,
      createDevWalletProvider,
      createPlaygroundProvider,
      devWalletAdapter,
      playgroundWallet,
    } = m;
    export const injectDevWalletProvider = (source, opts = {}) =>
      m.injectDevWalletProvider(source, { targetWindow: window, ...opts });
    export const injectPlaygroundProvider = (opts = {}) =>
      m.injectPlaygroundProvider({ targetWindow: window, ...opts });
  `,
  "@pact-toolbox/wallet-ecko": `
    const m = window.parent.__PACT_PREVIEW_SDK__.walletEcko;
    const wasm = window.parent.__PACT_PREVIEW_SDK__.wasm;
    const resolveEcko = () => {
      const own = window.kadena;
      if (own && (own.isKadena || own.isXWallet) && !own.isPactDevWallet && typeof own.request === "function") {
        return own;
      }
      try {
        const parent = window.parent && window.parent.kadena;
        if (parent && (parent.isKadena || parent.isXWallet) && !parent.isPactDevWallet && typeof parent.request === "function") {
          return parent;
        }
      } catch {}
      return undefined;
    };
    export const eckoWallet = (opts = {}) =>
      m.eckoWallet({ runtime: wasm, provider: resolveEcko, ...opts });
  `,
  "@pact-toolbox/wallet-chainweaver": `
    const m = window.parent.__PACT_PREVIEW_SDK__.walletChainweaver;
    const wasm = window.parent.__PACT_PREVIEW_SDK__.wasm;
    export const chainweaverWallet = (opts = {}) =>
      m.chainweaverWallet({ runtime: wasm, ...opts });
  `,
  "@pact-toolbox/dev-wallet": `
    const m = window.parent.__PACT_PREVIEW_SDK__.devWallet;
    export const {
      DevWallet, TESTNET, indexedDbStore, inlineBackend, memoryStore, workerBackend
    } = m;
  `,
  "virtual:pact-toolbox/network": `
    const m = window.parent.__PACT_PREVIEW_SDK__.getVirtualNetwork();
    export const network = m.network;
    export const networks = m.networks;
    export const chains = m.chains;
    export const namespace = m.namespace;
    export const accounts = m.accounts;
    export const onDeployed = m.onDeployed;
    export default m.network;
  `,
  "virtual:pact-toolbox/dev-wallet": `
    const m = window.parent.__PACT_PREVIEW_SDK__.getVirtualNetwork();
    export const devAccounts = m.accounts;
    export const devEndpoint = m.network.url;
    export const devNetworkId = m.network.id;
    export function mountDevWallet() {}
    export function PactDevWallet() { return null; }
    export default PactDevWallet;
  `,
};

async function ensureWalletUiBlobUrl(): Promise<string> {
  if (walletUiBlobUrlPromise === undefined) {
    walletUiBlobUrlPromise = (async () => {
      await ensureEsbuild();
      const mod = await import("../../../packages/wallet-ui/dist/elements.js?raw");
      const source = mod.default;
      const result = await esbuild.build({
        stdin: {
          contents: source,
          loader: "js",
          resolveDir: "/",
        },
        bundle: true,
        write: false,
        format: "esm",
        target: "es2022",
        plugins: [
          {
            name: "wallet-ui-externals",
            setup(build) {
              build.onResolve({ filter: /.*/ }, (args) => {
                if (args.path in SDK_BRIDGES) {
                  return { path: args.path, namespace: "sdk-bridge" };
                }
                return null;
              });
              build.onLoad({ filter: /.*/, namespace: "sdk-bridge" }, (args) => ({
                contents: SDK_BRIDGES[args.path] ?? "",
                loader: "js",
              }));
            },
          },
        ],
      });
      const text = result.outputFiles[0]?.text ?? "";
      const url = URL.createObjectURL(new Blob([text], { type: "text/javascript" }));
      walletUiBlobUrl = url;
      (globalThis as GlobalEsbuildState).__PACT_WALLET_UI_BLOB_URL__ = url;
      return url;
    })().catch((err) => {
      walletUiBlobUrlPromise = undefined;
      throw err;
    });
  }
  return walletUiBlobUrlPromise;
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

/**
 * Compiles a workspace web dApp (React + Vite/Rsbuild, Next.js client page, or
 * Vanilla TS) entirely in the browser using `esbuild-wasm`.
 */
export async function bundleWorkspaceApp(files: Files, entry: string): Promise<BundleOutcome> {
  try {
    await ensureEsbuild();

    const syntheticEntry =
      entry === "src/app/page.tsx" || entry === "src/App.tsx"
        ? `
          import { StrictMode } from "react";
          import { createRoot } from "react-dom/client";
          import PageOrApp, { App as NamedApp } from "./${entry}";
          const Root = NamedApp || PageOrApp;
          const el = document.getElementById("root") || document.getElementById("app") || document.body.firstElementChild;
          if (el && Root) {
            createRoot(el).render(
              <StrictMode>
                <Root />
              </StrictMode>,
            );
          }
        `
        : `import "./${entry}";`;

    const plugin: esbuild.Plugin = {
      name: "pact-playground-vfs",
      setup(build) {
        build.onResolve({ filter: /^__entry__$/ }, () => ({
          path: "__entry__.tsx",
          namespace: "vfs-entry",
        }));

        build.onLoad({ filter: /.*/, namespace: "vfs-entry" }, () => ({
          contents: syntheticEntry,
          loader: "tsx",
          resolveDir: "/",
        }));

        build.onResolve({ filter: /.*/ }, async (args) => {
          if (args.path === "@pact-toolbox/wallet-ui" || args.path === "@pact-toolbox/wallet-ui/elements") {
            const url = await ensureWalletUiBlobUrl();
            return { path: url, external: true };
          }
          if (args.path === "@pact-toolbox/react") {
            return { path: "index.js", namespace: "pact-react" };
          }
          if (args.namespace === "pact-react" && args.path.startsWith("./")) {
            return { path: args.path.slice(2), namespace: "pact-react" };
          }
          if (args.path in SDK_BRIDGES) {
            return { path: args.path, namespace: "sdk-bridge" };
          }
          if (args.path.startsWith(".") || args.path.startsWith("/")) {
            const importer = args.importer === "__entry__.tsx" ? "" : args.importer;
            const resolved = resolveWorkspaceFile(files, importer, args.path);
            if (resolved !== null) {
              return { path: resolved, namespace: "vfs" };
            }
            return {
              errors: [{ text: `Cannot resolve "${args.path}" from "${importer || entry}"` }],
            };
          }
          // Any other bare npm package resolves via esm.sh in the iframe
          return { path: `https://esm.sh/${args.path}`, external: true };
        });

        build.onLoad({ filter: /.*/, namespace: "pact-react" }, async (args) => {
          const pkgFiles = await loadReactPkgFiles();
          const text = pkgFiles[args.path];
          if (text === undefined) {
            return { errors: [{ text: `Missing @pact-toolbox/react module: ${args.path}` }] };
          }
          return { contents: text, loader: "js", resolveDir: "/" };
        });

        build.onLoad({ filter: /.*/, namespace: "sdk-bridge" }, (args) => ({
          contents: SDK_BRIDGES[args.path] ?? "",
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
          };
        });
      },
    };

    const result = await esbuild.build({
      entryPoints: ["__entry__"],
      bundle: true,
      write: false,
      format: "esm",
      target: "es2022",
      jsx: "automatic",
      outdir: "out",
      plugins: [plugin],
    });

    const jsFile = result.outputFiles.find((f) => f.path.endsWith(".js"));
    const cssFile = result.outputFiles.find((f) => f.path.endsWith(".css"));
    return {
      ok: true,
      js: jsFile?.text ?? "",
      css: cssFile?.text ?? "",
    };
  } catch (err) {
    return {
      ok: false,
      error: err instanceof Error ? err.message : String(err),
    };
  }
}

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
