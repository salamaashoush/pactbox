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
      const isDevMode = () => api.context.action === "dev";
      const currentMode = (): "dev" | "prod" => (isDevMode() ? "dev" : "prod");
      let session: DevSession | null = null;
      let unsubDeployed: (() => void) | null = null;

      // Ensure virtual module files exist before Rsbuild resolves imports.
      let virtuals = writeGeneratedVirtuals(project, "rsbuild", currentMode(), options);

      api.onBeforeStartDevServer?.(async () => {
        if (!isDevMode()) return;
        session = await ensureDevSession({ ...options, root: project.root });
        virtuals = writeGeneratedVirtuals(project, "rsbuild", "dev", options, session.devJson());
        unsubDeployed = session.onDeployed(() => {
          virtuals = writeGeneratedVirtuals(project, "rsbuild", "dev", options, session?.devJson() ?? null);
        });
        session.onFailed((ev) => {
          const loc = ev.file ? `${ev.file}:${ev.line ?? 1}:${ev.column ?? 1}: ` : "";
          console.error(`[pact] deploy failed: ${loc}${ev.message}`);
        });
      });

      api.onCloseDevServer?.(async () => {
        unsubDeployed?.();
        unsubDeployed = null;
        if (session?.owned) {
          await session.close();
          session = null;
        }
      });

      api.onExit?.(() => {
        unsubDeployed?.();
        unsubDeployed = null;
        if (session?.owned) {
          session.killSync();
          session = null;
        }
      });

      api.modifyEnvironmentConfig?.((config) => {
        const output = (config.output as { target?: string } | undefined) ?? {};
        const isNode = output.target === "node";
        const resolve = (config.resolve as Record<string, unknown> | undefined) ?? {};
        const existingAlias = resolve.alias;
        const alias =
          existingAlias !== null && typeof existingAlias === "object" && !Array.isArray(existingAlias)
            ? { ...(existingAlias as Record<string, string>) }
            : {};
        alias[VIRTUAL_NETWORK_ID] = virtuals.networkPath;
        alias[VIRTUAL_DEV_WALLET_ID] = virtuals.devWalletPath;
        if (isNode && project.codegenRuntime === "wasm") {
          alias["@pact-toolbox/wasm"] = "@pact-toolbox/node";
        }
        config.resolve = { ...resolve, alias };

        // Inject dev-wallet via source.preEntry in dev browser builds (real bundled entry, never bare import in inline <script>).
        if (isDevMode() && options.devWallet !== false && !isNode) {
          const source = (config.source as Record<string, unknown> | undefined) ?? {};
          const prev = source.preEntry;
          const prevList = Array.isArray(prev) ? prev : typeof prev === "string" ? [prev] : [];
          if (!prevList.includes(virtuals.devWalletPath)) {
            config.source = { ...source, preEntry: [virtuals.devWalletPath, ...prevList] };
          }
        }
        return config;
      });

      api.modifyRspackConfig?.((config, ctx) => {
        const resolve = (config.resolve as Record<string, unknown> | undefined) ?? {};
        const existingAlias = resolve.alias;
        const alias =
          existingAlias !== null && typeof existingAlias === "object" && !Array.isArray(existingAlias)
            ? { ...(existingAlias as Record<string, string>) }
            : {};
        alias[VIRTUAL_NETWORK_ID] = virtuals.networkPath;
        alias[VIRTUAL_DEV_WALLET_ID] = virtuals.devWalletPath;
        if (ctx?.target === "node" && project.codegenRuntime === "wasm") {
          alias["@pact-toolbox/wasm"] = "@pact-toolbox/node";
        }
        config.resolve = { ...resolve, alias };

        if (!isDevMode()) {
          const plugins = Array.isArray(config.plugins) ? [...config.plugins] : [];
          plugins.push({
            name: "pact-toolbox:rsbuild:scan",
            apply(compiler: CompilerLike) {
              compiler.hooks.thisCompilation?.tap("pact-toolbox:rsbuild:scan", (compilation: CompilationLike) => {
                compilation.hooks?.processAssets?.tap(
                  { name: "pact-toolbox:rsbuild:scan", stage: 5000 },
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
    },
  };
}

export const pactToolbox = pluginPactToolbox;
export default pluginPactToolbox;
