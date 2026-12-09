import { mkdirSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";

import { type ProjectInfo, projectInfo } from "@pactbox/toolchain";

import { type OutputFile, scanOutputsForDevSecrets } from "./scan.js";
import { type DevSession, ensureDevSession } from "./session.js";
import {
  type PactboxPluginOptions,
  VIRTUAL_DEV_WALLET_ID,
  VIRTUAL_NETWORK_ID,
} from "./types.js";
import { readDevJson, renderDevWalletModule, renderNetworkModule } from "./virtual.js";

/** The part of webpack's and Rspack's namespace this package uses. */
export interface BundlerNamespace {
  readonly NormalModuleReplacementPlugin: new (resourceRegExp: RegExp, newResource: string) => {
    apply(compiler: CompilerLike): void;
  };
}

export interface CompilerLike {
  readonly context?: string;
  readonly webpack: BundlerNamespace;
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
        fn: (assets: Record<string, { source(): string | Uint8Array }>) => void,
      ): void;
    };
  };
}

export interface CompilerPlugin {
  readonly name: string;
  apply(compiler: CompilerLike): void;
}

/** Returns true when `@pactbox/node` is resolvable from `root` or the current process. */
export function canResolveNodeRuntime(root?: string): boolean {
  if (root !== undefined) {
    try {
      createRequire(join(root, "package.json")).resolve("@pactbox/node");
      return true;
    } catch {
      // fall through to loader resolution
    }
  }
  try {
    import.meta.resolve("@pactbox/node");
    return true;
  } catch {
    return false;
  }
}

/** Shared webpack/rspack plugin that scans emitted production assets for leaked dev secrets. */
export function createSecretScanPlugin(name: string, devSecrets: readonly string[]): CompilerPlugin {
  return {
    name,
    apply(compiler: CompilerLike) {
      compiler.hooks.thisCompilation?.tap(name, (compilation: CompilationLike) => {
        compilation.hooks?.processAssets?.tap({ name, stage: 5000 }, (assets) => {
          const outputs: OutputFile[] = [];
          for (const [file, asset] of Object.entries(assets)) {
            const raw = asset.source();
            outputs.push({ file, content: typeof raw === "string" ? raw : Buffer.from(raw) });
          }
          try {
            scanOutputsForDevSecrets(outputs, devSecrets);
          } catch (err) {
            compilation.errors.push(err instanceof Error ? err : new Error(String(err)));
          }
        });
      });
    },
  };
}

export function writeGeneratedVirtuals(
  project: ProjectInfo,
  subdir: string,
  mode: "dev" | "prod",
  options: PactboxPluginOptions,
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
  writeFileSync(
    devWalletPath,
    renderDevWalletModule(mode, devJson, {
      projectRoot: project.root,
      ...(options.devWallet !== undefined ? { devWallet: options.devWallet } : {}),
    }),
  );
  return { networkPath, devWalletPath };
}

/**
 * Points each virtual module id at its generated file. webpack and Rspack read
 * `virtual:` as a URI scheme before any alias applies, so the request is
 * replaced before resolution instead.
 */
export function virtualModulePlugins(
  bundler: BundlerNamespace,
  paths: { readonly networkPath: string; readonly devWalletPath: string },
): readonly { apply(compiler: CompilerLike): void }[] {
  const exact = (id: string) => new RegExp(`^${id.replace(/[/\\^$.*+?()[\]{}|-]/g, "\\$&")}$`);
  return [
    new bundler.NormalModuleReplacementPlugin(exact(VIRTUAL_NETWORK_ID), paths.networkPath),
    new bundler.NormalModuleReplacementPlugin(exact(VIRTUAL_DEV_WALLET_ID), paths.devWalletPath),
  ];
}

function isNodeTarget(target: string | readonly string[] | undefined): boolean {
  if (typeof target === "string") return target === "node" || target.startsWith("node");
  if (Array.isArray(target)) return target.some((t) => typeof t === "string" && (t === "node" || t.startsWith("node")));
  return false;
}

function injectEntry(entry: unknown, devWalletPath: string): unknown {
  if (typeof entry === "string") {
    return entry === devWalletPath ? entry : [devWalletPath, entry];
  }
  if (Array.isArray(entry)) {
    return entry.includes(devWalletPath) ? entry : [devWalletPath, ...entry];
  }
  if (typeof entry === "function") {
    const fn = entry as () => unknown | Promise<unknown>;
    return async () => injectEntry(await fn(), devWalletPath);
  }
  if (entry !== null && typeof entry === "object") {
    const updated: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(entry as Record<string, unknown>)) {
      if (typeof value === "string") {
        updated[key] = value === devWalletPath ? value : [devWalletPath, value];
      } else if (Array.isArray(value)) {
        updated[key] = value.includes(devWalletPath) ? value : [devWalletPath, ...value];
      } else if (value !== null && typeof value === "object" && "import" in value) {
        const desc = value as { import?: string | string[] };
        const prev = desc.import;
        const nextImport =
          typeof prev === "string"
            ? prev === devWalletPath
              ? [prev]
              : [devWalletPath, prev]
            : Array.isArray(prev)
              ? prev.includes(devWalletPath)
                ? prev
                : [devWalletPath, ...prev]
              : [devWalletPath];
        updated[key] = { ...desc, import: nextImport };
      } else {
        updated[key] = value;
      }
    }
    return updated;
  }
  return entry;
}

/**
 * Shared compiler plugin used by `@pactbox/unplugin/rspack` and
 * `@pactbox/unplugin/webpack`.
 *
 * Decides dev vs prod strictly from `compiler.options.mode === "development"`,
 * never from `NODE_ENV`.
 */
export function createCompilerPlugin(
  bundler: "rspack" | "webpack",
  options: PactboxPluginOptions = {},
): CompilerPlugin {
  let session: DevSession | null = null;
  let startedWatch = false;
  let unsubDeployed: (() => void) | null = null;

  return {
    name: `pactbox:${bundler}`,

    apply(compiler) {
      const root = options.root ?? compiler.context ?? process.cwd();
      const project = projectInfo(root);
      const isDev = compiler.options.mode === "development";
      const mode: "dev" | "prod" = isDev ? "dev" : "prod";

      // Ensure virtual module files exist on disk before resolve/compile begins.
      const { networkPath, devWalletPath } = writeGeneratedVirtuals(project, bundler, mode, options);

      for (const plugin of virtualModulePlugins(compiler.webpack, { networkPath, devWalletPath })) {
        plugin.apply(compiler);
      }
      if (isNodeTarget(compiler.options.target) && project.codegenRuntime === "wasm" && canResolveNodeRuntime(project.root)) {
        compiler.options.resolve ??= {};
        if (
          compiler.options.resolve.alias === undefined ||
          typeof compiler.options.resolve.alias !== "object" ||
          Array.isArray(compiler.options.resolve.alias)
        ) {
          compiler.options.resolve.alias = {};
        }
        compiler.options.resolve.alias["@pactbox/wasm"] = "@pactbox/node";
      }

      // Prepend dev wallet to browser entries (string, array, descriptor map, or dynamic function).
      if (isDev && options.devWallet !== false && !isNodeTarget(compiler.options.target)) {
        compiler.options.entry = injectEntry(compiler.options.entry, devWalletPath);
      }

      compiler.hooks.watchRun?.tapPromise(`pactbox:${bundler}`, async () => {
        if (!isDev) return;
        if (!startedWatch) {
          startedWatch = true;
          try {
            session = await ensureDevSession({ ...options, root: project.root });
            writeGeneratedVirtuals(project, bundler, "dev", options, session.devJson());
            unsubDeployed = session.onDeployed(() => {
              writeGeneratedVirtuals(project, bundler, "dev", options, session?.devJson() ?? null);
            });
          } catch (err) {
            startedWatch = false;
            throw err;
          }
        }
      });

      compiler.hooks.beforeRun?.tapPromise(`pactbox:${bundler}`, async () => {
        writeGeneratedVirtuals(project, bundler, mode, options);
      });

      compiler.hooks.watchClose?.tap(`pactbox:${bundler}`, () => {
        unsubDeployed?.();
        unsubDeployed = null;
        startedWatch = false;
        if (session?.owned) {
          session.killSync();
          session = null;
        }
      });

      compiler.hooks.shutdown?.tapPromise(`pactbox:${bundler}`, async () => {
        unsubDeployed?.();
        unsubDeployed = null;
        startedWatch = false;
        if (session?.owned) {
          await session.close();
          session = null;
        }
      });

      // Production secret scan over every emitted asset (PROCESS_ASSETS_STAGE_REPORT = 5000).
      if (!isDev) {
        createSecretScanPlugin(`pactbox:${bundler}:scan`, project.devSecrets).apply(compiler);
      }
    },
  };
}
