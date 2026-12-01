import { type ProjectInfo, projectInfo } from "@pact-toolbox/toolchain";

import { type OutputFile, scanOutputsForDevSecrets } from "./scan.js";
import { type DevSession, ensureDevSession } from "./session.js";
import {
  type PactToolboxPluginOptions,
  VIRTUAL_DEV_WALLET_ID,
  VIRTUAL_NETWORK_ID,
} from "./types.js";
import { type CompilationLike, type CompilerLike, writeGeneratedVirtuals } from "./webpack-core.js";

export interface RsbuildPluginLike {
  readonly name: string;
  setup(api: RsbuildPluginApiLike): void;
}

interface RsbuildPluginApiLike {
  readonly context: {
    readonly rootPath?: string;
    readonly action?: "dev" | "build" | "preview" | string;
  };
  onBeforeStartDevServer?(fn: () => Promise<void> | void): void;
  onCloseDevServer?(fn: () => Promise<void> | void): void;
  onExit?(fn: () => void): void;
  modifyEnvironmentConfig?(
    fn: (
      config: Record<string, unknown>,
      ctx: { name: string; mergeEnvironmentConfig?: (...args: Record<string, unknown>[]) => Record<string, unknown> },
    ) => Record<string, unknown> | void,
  ): void;
  modifyRspackConfig?(fn: (config: Record<string, unknown>, ctx: { target?: string }) => Record<string, unknown> | void): void;
  modifyHTMLTags?(
    fn: (tags: { headTags: unknown[]; bodyTags: unknown[] }) => { headTags: unknown[]; bodyTags: unknown[] },
  ): void;
}

/**
 * Rsbuild plugin (`@pact-toolbox/unplugin/rsbuild`).
 *
 * - Uses `api.context.action === "dev"` (never `NODE_ENV`) to decide dev vs prod.
 * - Starts or attaches to `pact dev` in `onBeforeStartDevServer` (before first
 *   compile) and shuts down cleanly in `onCloseDevServer` / `onExit`.
 * - Aliases `@pact-toolbox/wasm` -> `@pact-toolbox/node` for `node` environments.
 * - Injects the dev wallet script tag in dev mode only, and scans every emitted
 *   production asset in `processAssets`.
 */
export function pluginPactToolbox(options: PactToolboxPluginOptions = {}): RsbuildPluginLike {
  return {
    name: "pact-toolbox:rsbuild",

    setup(api) {
      const root = options.root ?? api.context.rootPath ?? process.cwd();
      const project: ProjectInfo = projectInfo(root);
      const isDev = api.context.action === "dev";
      const mode: "dev" | "prod" = isDev ? "dev" : "prod";
      let session: DevSession | null = null;

      // Ensure virtual module files exist before Rsbuild resolves imports.
      let virtuals = writeGeneratedVirtuals(project, "rsbuild", mode, options);

      api.onBeforeStartDevServer?.(async () => {
        if (!isDev) return;
        session = await ensureDevSession({ ...options, root: project.root });
        virtuals = writeGeneratedVirtuals(project, "rsbuild", "dev", options, session.devJson());
        session.onFailed((ev) => {
          const loc = ev.file ? `${ev.file}:${ev.line ?? 1}:${ev.column ?? 1}: ` : "";
          console.error(`[pact] deploy failed: ${loc}${ev.message}`);
        });
      });

      api.onCloseDevServer?.(async () => {
        if (session?.owned) {
          await session.close();
          session = null;
        }
      });

      api.onExit?.(() => {
        if (session?.owned) {
          session.killSync();
          session = null;
        }
      });

      api.modifyEnvironmentConfig?.((config) => {
        const output = (config.output as { target?: string } | undefined) ?? {};
        const resolve = ((config.resolve as Record<string, unknown> | undefined) ?? {});
        const alias = { ...((resolve.alias as Record<string, string> | undefined) ?? {}) };
        alias[VIRTUAL_NETWORK_ID] = virtuals.networkPath;
        alias[VIRTUAL_DEV_WALLET_ID] = virtuals.devWalletPath;
        if (output.target === "node" && project.codegenRuntime === "wasm") {
          alias["@pact-toolbox/wasm"] = "@pact-toolbox/node";
        }
        config.resolve = { ...resolve, alias };
        return config;
      });

      api.modifyRspackConfig?.((config, ctx) => {
        const resolve = ((config.resolve as Record<string, unknown> | undefined) ?? {});
        const alias = { ...((resolve.alias as Record<string, string> | undefined) ?? {}) };
        alias[VIRTUAL_NETWORK_ID] = virtuals.networkPath;
        alias[VIRTUAL_DEV_WALLET_ID] = virtuals.devWalletPath;
        if (ctx?.target === "node" && project.codegenRuntime === "wasm") {
          alias["@pact-toolbox/wasm"] = "@pact-toolbox/node";
        }
        config.resolve = { ...resolve, alias };

        if (!isDev) {
          const plugins = Array.isArray(config.plugins) ? [...config.plugins] : [];
          plugins.push({
            name: "pact-toolbox:rsbuild:scan",
            apply(compiler: CompilerLike) {
              compiler.hooks.thisCompilation?.tap("pact-toolbox:rsbuild:scan", (compilation: CompilationLike) => {
                compilation.hooks?.processAssets?.tap(
                  { name: "pact-toolbox:rsbuild:scan" },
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
            },
          });
          config.plugins = plugins;
        }
        return config;
      });

      if (isDev && options.devWallet !== false) {
        api.modifyHTMLTags?.(({ headTags, bodyTags }) => ({
          headTags,
          bodyTags: [
            ...bodyTags,
            {
              tag: "script",
              attrs: { type: "module" },
              children: `import ${JSON.stringify(VIRTUAL_DEV_WALLET_ID)};`,
            },
          ],
        }));
      }
    },
  };
}

export const pactToolbox = pluginPactToolbox;
export default pluginPactToolbox;
