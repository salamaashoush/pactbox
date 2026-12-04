import { type ProjectInfo, projectInfo } from "@pact-toolbox/toolchain";

import { type OutputFile, scanOutputsForDevSecrets } from "./scan.js";
import { type DevSession, ensureDevSession } from "./session.js";
import {
  type PactToolboxPluginOptions,
  RESOLVED_DEV_WALLET_ID,
  RESOLVED_NETWORK_ID,
  VIRTUAL_DEV_WALLET_ID,
  VIRTUAL_NETWORK_ID,
} from "./types.js";
import { readDevJson, renderDevWalletModule, renderNetworkModule } from "./virtual.js";
import { canResolveNodeRuntime } from "./webpack-core.js";

export interface VitePluginLike {
  readonly name: string;
  readonly enforce?: "pre" | "post";
  config?: (config: Record<string, unknown>, env: { command: string; mode: string }) => Record<string, unknown> | void;
  configResolved?: (config: { root?: string; command?: string }) => void;
  configureServer?: (server: ViteDevServerLike) => Promise<void> | void;
  resolveId?: (id: string) => string | undefined;
  load?: (
    this: { environment?: { mode?: string; config?: { consumer?: string } } },
    id: string,
    options?: { readonly ssr?: boolean },
  ) => string | undefined;
  transformIndexHtml?: (html: string) => { html: string; tags: readonly HtmlTagDescriptor[] } | readonly HtmlTagDescriptor[];
  writeBundle?: (
    outputOptions: { dir?: string },
    bundle: Record<string, { type: string; fileName: string; code?: string; source?: string | Uint8Array }>,
  ) => void;
}

interface ViteDevServerLike {
  readonly config?: { root?: string };
  readonly moduleGraph?: {
    getModuleById?(id: string): unknown;
    invalidateModule?(mod: unknown): void;
  };
  readonly hot?: {
    send(payload: {
      type: "error";
      err: { message: string; stack: string; plugin?: string; loc?: { file?: string; line?: number; column?: number } };
    }): void;
  };
  readonly httpServer?: { once?(event: string, listener: () => void): void } | null;
}

interface HtmlTagDescriptor {
  readonly tag: string;
  readonly attrs?: Record<string, string | boolean>;
  readonly injectTo?: "head" | "body" | "head-prepend" | "body-prepend";
}

/**
 * Vite plugin for Pact projects (`@pact-toolbox/unplugin/vite`).
 *
 * - Inert under Vitest (`process.env.VITEST`), where `@pact-toolbox/vitest`
 *   provides `virtual:pact-toolbox/network` against each worker's isolated fork.
 * - Starts or attaches to `pact dev` in `configureServer`, forwards deploy
 *   failures to Vite's error overlay, and injects the dev wallet in serve mode.
 * - Aliases `@pact-toolbox/wasm` to `@pact-toolbox/node` for SSR/server builds.
 * - Scans every emitted production asset for leaked development secret keys.
 */
export function pactToolbox(options: PactToolboxPluginOptions = {}): VitePluginLike {
  if (process.env.VITEST) {
    return { name: "pact-toolbox:inert-under-vitest" };
  }

  let root = options.root ?? process.cwd();
  let isServe = false;
  let cachedProject: ProjectInfo | null = null;
  let session: DevSession | null = null;

  const getProject = (): ProjectInfo => {
    cachedProject ??= projectInfo(root);
    return cachedProject;
  };

  return {
    name: "pact-toolbox",
    enforce: "pre",

    config(userConfig, env) {
      isServe = env.command === "serve";
      if (typeof userConfig.root === "string" && options.root === undefined) {
        root = userConfig.root;
      }
      const project = getProject();
      // `@pact-toolbox/wasm` instantiates its module with a top-level await,
      // which Vite's default targets refuse.
      const build = userConfig.build as { readonly target?: unknown } | undefined;
      const optimizeDeps = userConfig.optimizeDeps as
        | { readonly esbuildOptions?: { readonly target?: unknown } }
        | undefined;
      const topLevelAwait = {
        ...(build?.target === undefined && { build: { target: "es2022" } }),
        ...(optimizeDeps?.esbuildOptions?.target === undefined && {
          optimizeDeps: { esbuildOptions: { target: "es2022" } },
        }),
      };
      if (project.codegenRuntime !== "wasm" || !canResolveNodeRuntime(project.root)) return topLevelAwait;
      return {
        ...topLevelAwait,
        environments: {
          ssr: {
            resolve: {
              alias: { "@pact-toolbox/wasm": "@pact-toolbox/node" },
            },
          },
        },
      };
    },

    configResolved(config) {
      if (config.root && options.root === undefined) {
        root = config.root;
        cachedProject = null;
      }
      if (config.command) {
        isServe = config.command === "serve";
      }
    },

    async configureServer(server) {
      isServe = true;
      if (server.config?.root && options.root === undefined) {
        root = server.config.root;
        cachedProject = null;
      }
      session = await ensureDevSession({ ...options, root });
      cachedProject = session.project;

      const invalidateVirtuals = () => {
        for (const id of [RESOLVED_NETWORK_ID, RESOLVED_DEV_WALLET_ID]) {
          const mod = server.moduleGraph?.getModuleById?.(id);
          if (mod) server.moduleGraph?.invalidateModule?.(mod);
        }
      };

      const unsubDeployed = session.onDeployed(() => {
        invalidateVirtuals();
      });

      const unsubFail = session.onFailed((ev) => {
        server.hot?.send({
          type: "error",
          err: {
            plugin: "pact-toolbox",
            message: ev.message,
            stack: ev.file ? `${ev.file}:${ev.line ?? 1}:${ev.column ?? 1}` : "",
            ...(ev.file && {
              loc: {
                file: ev.file,
                ...(ev.line !== null && { line: ev.line }),
                ...(ev.column !== null && { column: ev.column }),
              },
            }),
          },
        });
      });

      const cleanup = () => {
        unsubDeployed();
        unsubFail();
        if (session?.owned) {
          void session.close();
          session = null;
        }
      };

      if (server.httpServer?.once) {
        server.httpServer.once("close", cleanup);
      } else {
        process.once("exit", () => {
          unsubDeployed();
          unsubFail();
          if (session?.owned) {
            session.killSync();
            session = null;
          }
        });
      }
    },

    resolveId(id) {
      if (id === VIRTUAL_NETWORK_ID) return RESOLVED_NETWORK_ID;
      if (id === VIRTUAL_DEV_WALLET_ID) return RESOLVED_DEV_WALLET_ID;
      return undefined;
    },

    load(id, loadOptions) {
      const mode: "dev" | "prod" =
        this?.environment?.mode !== undefined
          ? this.environment.mode === "dev"
            ? "dev"
            : "prod"
          : isServe
            ? "dev"
            : "prod";

      if (id === RESOLVED_NETWORK_ID) {
        const project = getProject();
        const isServerEnv = this?.environment?.config?.consumer === "server" || loadOptions?.ssr === true;
        return renderNetworkModule({
          mode,
          project,
          devJson: mode === "dev" ? (session?.devJson() ?? readDevJson(project.root)) : null,
          ...(options.network !== undefined && { network: options.network }),
          ...(options.allowLocal !== undefined && { allowLocal: options.allowLocal }),
          ...(isServerEnv &&
            project.codegenRuntime === "wasm" &&
            canResolveNodeRuntime(project.root) && { runtimePkg: "@pact-toolbox/node" }),
        });
      }
      if (id === RESOLVED_DEV_WALLET_ID) {
        const project = getProject();
        return renderDevWalletModule(
          mode,
          mode === "dev" ? (session?.devJson() ?? readDevJson(project.root)) : null,
        );
      }
      return undefined;
    },

    transformIndexHtml(html) {
      if (!isServe || options.devWallet === false) {
        return { html, tags: [] };
      }
      return {
        html,
        tags: [
          {
            tag: "script",
            attrs: { type: "module", src: `/@id/__x00__${VIRTUAL_DEV_WALLET_ID}` },
            injectTo: "body",
          },
        ],
      };
    },

    writeBundle(_outputOptions, bundle) {
      if (isServe) return;
      const project = getProject();
      const outputs: OutputFile[] = [];
      for (const [fileName, asset] of Object.entries(bundle)) {
        if (asset.type === "chunk" && typeof asset.code === "string") {
          outputs.push({ file: asset.fileName ?? fileName, content: asset.code });
        } else if (asset.type === "asset") {
          const content =
            typeof asset.source === "string"
              ? asset.source
              : asset.source instanceof Uint8Array
                ? Buffer.from(asset.source).toString("utf8")
                : "";
          outputs.push({ file: asset.fileName ?? fileName, content });
        }
      }
      scanOutputsForDevSecrets(outputs, project.devSecrets);
    },
  };
}
