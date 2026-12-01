import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { type ProjectInfo, projectInfo } from "@pact-toolbox/toolchain";

import { type OutputFile, scanOutputsForDevSecrets } from "./scan.js";
import { type DevSession, ensureDevSession } from "./session.js";
import {
  type PactToolboxPluginOptions,
  VIRTUAL_DEV_WALLET_ID,
  VIRTUAL_NETWORK_ID,
} from "./types.js";
import { readDevJson, renderDevWalletModule, renderNetworkModule } from "./virtual.js";

export interface CompilerLike {
  readonly context?: string;
  readonly options: {
    mode?: string;
    target?: string | readonly string[];
    resolve?: { alias?: Record<string, string | false | readonly string[]> };
    entry?: unknown;
  };
  readonly hooks: {
    watchRun?: { tapPromise(name: string, fn: () => Promise<void>): void };
    beforeRun?: { tapPromise(name: string, fn: () => Promise<void>): void };
    watchClose?: { tap(name: string, fn: () => void): void };
    shutdown?: { tapPromise(name: string, fn: () => Promise<void>): void };
    thisCompilation?: {
      tap(name: string, fn: (compilation: CompilationLike) => void): void;
    };
  };
}

export interface CompilationLike {
  readonly errors: unknown[];
  readonly hooks?: {
    processAssets?: {
      tap(
        options: { name: string; stage?: number } | string,
        fn: (assets: Record<string, { source(): string | Buffer }>) => void,
      ): void;
    };
  };
}

export interface CompilerPlugin {
  readonly name: string;
  apply(compiler: CompilerLike): void;
}

export function writeGeneratedVirtuals(
  project: ProjectInfo,
  subdir: string,
  mode: "dev" | "prod",
  options: PactToolboxPluginOptions,
  devJson = mode === "dev" ? readDevJson(project.root) : null,
): { networkPath: string; devWalletPath: string } {
  const dir = join(project.root, ".pact", subdir);
  mkdirSync(dir, { recursive: true });
  const networkPath = join(dir, "network.mjs");
  const devWalletPath = join(dir, "dev-wallet.mjs");
  writeFileSync(
    networkPath,
    renderNetworkModule({
      mode,
      project,
      devJson,
      ...(options.network !== undefined && { network: options.network }),
      ...(options.allowLocal !== undefined && { allowLocal: options.allowLocal }),
    }),
  );
  writeFileSync(devWalletPath, renderDevWalletModule(mode, devJson));
  return { networkPath, devWalletPath };
}

function isNodeTarget(target: string | readonly string[] | undefined): boolean {
  if (typeof target === "string") return target === "node" || target.startsWith("node");
  if (Array.isArray(target)) return target.some((t) => typeof t === "string" && (t === "node" || t.startsWith("node")));
  return false;
}

/**
 * Shared compiler plugin used by `@pact-toolbox/unplugin/rspack` and
 * `@pact-toolbox/unplugin/webpack`.
 *
 * Decides dev vs prod strictly from `compiler.options.mode === "development"`,
 * never from `NODE_ENV`.
 */
export function createCompilerPlugin(
  bundler: "rspack" | "webpack",
  options: PactToolboxPluginOptions = {},
): CompilerPlugin {
  let session: DevSession | null = null;
  let startedWatch = false;

  return {
    name: `pact-toolbox:${bundler}`,

    apply(compiler) {
      const root = options.root ?? compiler.context ?? process.cwd();
      const project = projectInfo(root);
      const isDev = compiler.options.mode === "development";
      const mode: "dev" | "prod" = isDev ? "dev" : "prod";

      // Ensure virtual module files exist on disk before resolve/compile begins.
      const { networkPath, devWalletPath } = writeGeneratedVirtuals(project, bundler, mode, options);

      compiler.options.resolve ??= {};
      compiler.options.resolve.alias ??= {};
      compiler.options.resolve.alias[VIRTUAL_NETWORK_ID] = networkPath;
      compiler.options.resolve.alias[VIRTUAL_DEV_WALLET_ID] = devWalletPath;
      if (isNodeTarget(compiler.options.target) && project.codegenRuntime === "wasm") {
        compiler.options.resolve.alias["@pact-toolbox/wasm"] = "@pact-toolbox/node";
      }

      // Prepend dev wallet to static browser entry arrays in development mode.
      if (isDev && options.devWallet !== false && !isNodeTarget(compiler.options.target)) {
        const entry = compiler.options.entry;
        if (typeof entry === "string") {
          compiler.options.entry = [devWalletPath, entry];
        } else if (Array.isArray(entry)) {
          if (!entry.includes(devWalletPath)) {
            compiler.options.entry = [devWalletPath, ...entry];
          }
        }
      }

      compiler.hooks.watchRun?.tapPromise(`pact-toolbox:${bundler}`, async () => {
        if (!isDev) return;
        if (!startedWatch) {
          startedWatch = true;
          session = await ensureDevSession({ ...options, root: project.root });
          writeGeneratedVirtuals(project, bundler, "dev", options, session.devJson());
        }
      });

      compiler.hooks.beforeRun?.tapPromise(`pact-toolbox:${bundler}`, async () => {
        writeGeneratedVirtuals(project, bundler, mode, options);
      });

      compiler.hooks.watchClose?.tap(`pact-toolbox:${bundler}`, () => {
        if (session?.owned) {
          session.killSync();
          session = null;
        }
      });

      compiler.hooks.shutdown?.tapPromise(`pact-toolbox:${bundler}`, async () => {
        if (session?.owned) {
          await session.close();
          session = null;
        }
      });

      // Production secret scan over every emitted asset.
      if (!isDev) {
        compiler.hooks.thisCompilation?.tap(`pact-toolbox:${bundler}:scan`, (compilation) => {
          compilation.hooks?.processAssets?.tap(
            { name: `pact-toolbox:${bundler}:scan` },
            (assets) => {
              const outputs: OutputFile[] = [];
              for (const [file, asset] of Object.entries(assets)) {
                const raw = asset.source();
                const content = typeof raw === "string" ? raw : Buffer.from(raw).toString("utf8");
                outputs.push({ file, content });
              }
              try {
                scanOutputsForDevSecrets(outputs, project.devSecrets);
              } catch (err) {
                compilation.errors.push(err instanceof Error ? err : new Error(String(err)));
              }
            },
          );
        });
      }
    },
  };
}
