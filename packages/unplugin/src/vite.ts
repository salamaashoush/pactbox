import { type ProjectInfo, projectInfo } from "@pactbox/toolchain";

import { type OutputFile, scanOutputsForDevSecrets } from "./scan.js";
import { type DevSession, ensureDevSession } from "./session.js";
import {
  type PactboxPluginOptions,
  RESOLVED_DEV_WALLET_ID,
  RESOLVED_NETWORK_ID,
  VIRTUAL_DEV_WALLET_ID,
  VIRTUAL_NETWORK_ID,
} from "./types.js";
import { readDevJson, renderDevWalletModule, renderNetworkModule } from "./virtual.js";
import { canResolveNodeRuntime } from "./webpack-core.js";

interface ViteUserConfigLike {
  readonly root?: string;
  readonly build?: { readonly target?: unknown };
}

interface ViteConfigLike {
  build?: { target: string };
  optimizeDeps: { exclude: string[] };
}

interface ViteEnvironmentConfigLike {
  readonly consumer?: string;
}

interface ViteEnvironmentLike {
  readonly mode?: string;
  readonly config?: { readonly consumer?: string };
}

interface ResolvedIdLike {
  readonly id: string;
  readonly external?: boolean | "absolute" | "relative";
}

interface ResolveContextLike {
  readonly environment?: ViteEnvironmentLike;
  resolve(source: string, importer?: string, options?: { skipSelf?: boolean }): Promise<ResolvedIdLike | null>;
}

const WASM_RUNTIME = "@pactbox/wasm";
const NODE_RUNTIME = "@pactbox/node";

export interface VitePluginLike {
  readonly name: string;
  readonly enforce?: "pre" | "post";
  config?: (config: ViteUserConfigLike, env: { command: string; mode: string }) => ViteConfigLike;
  configEnvironment?: (
    name: string,
    config: ViteEnvironmentConfigLike,
  ) => { resolve: { noExternal: string[] } } | undefined;
  configResolved?: (config: { root?: string; command?: string }) => void;
  configureServer?: (server: ViteDevServerLike) => Promise<void> | void;
  resolveId?: (
    this: ResolveContextLike,
    id: string,
    importer?: string,
    options?: { readonly ssr?: boolean },
  ) => string | Promise<ResolvedIdLike | null> | undefined;
  load?: (
    this: { environment?: ViteEnvironmentLike },
    id: string,
    options?: { readonly ssr?: boolean },
  ) => string | undefined;
  transformIndexHtml?: (html: string) => { html: string; tags: HtmlTagDescriptor[] } | HtmlTagDescriptor[];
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
    send(
      payload:
        | {
            type: "error";
            err: {
              message: string;
              stack: string;
              plugin?: string;
              loc?: { file?: string; line?: number; column?: number };
            };
          }
        | { type: "full-reload"; path?: string },
    ): void;
  };
  readonly httpServer?: { once?(event: string, listener: () => void): void } | null;
}

interface HtmlTagDescriptor {
  readonly tag: string;
  readonly attrs?: Record<string, string | boolean>;
  readonly injectTo?: "head" | "body" | "head-prepend" | "body-prepend";
}

/**
 * Vite plugin for Pact projects (`@pactbox/unplugin/vite`).
 *
 * - Inert under Vitest (`process.env.VITEST`), where `@pactbox/vitest`
 *   provides `virtual:pactbox/network` against each worker's isolated fork.
 * - Starts or attaches to `pact dev` in `configureServer`, forwards deploy
 *   failures to Vite's error overlay, and injects the dev wallet in serve mode.
 * - Resolves `@pactbox/wasm` to `@pactbox/node` in server environments.
 * - Scans every emitted production asset for leaked development secret keys.
 */
export function pactbox(options: PactboxPluginOptions = {}): VitePluginLike {
  if (process.env.VITEST) {
    return { name: "pactbox:inert-under-vitest" };
  }

  let root = options.root ?? process.cwd();
  let isServe = false;
  let cachedProject: ProjectInfo | null = null;
  let session: DevSession | null = null;

  const getProject = (): ProjectInfo => {
    cachedProject ??= projectInfo(root);
    return cachedProject;
  };
  const serverRuntime = (): boolean => {
    const project = getProject();
    return project.codegenRuntime === "wasm" && canResolveNodeRuntime(project.root);
  };

  return {
    name: "pactbox",
    enforce: "pre",

    config(userConfig, env) {
      isServe = env.command === "serve";
      if (userConfig.root !== undefined && options.root === undefined) {
        root = userConfig.root;
      }
      // `@pactbox/wasm` instantiates its module with a top-level await,
      // which Vite's default build targets refuse. It and the dev wallet
      // fetch their wasm from beside their own modules, which pre-bundling
      // would move away from them.
      return {
        ...(userConfig.build?.target === undefined && { build: { target: "es2022" } }),
        optimizeDeps: { exclude: [WASM_RUNTIME, "@pactbox/dev-wallet"] },
      };
    },

    // Vite externalizes a server environment's dependencies before any
    // plugin resolves them; `resolveId` sees `@pactbox/wasm` there only
    // once it is not external.
    configEnvironment(name, config) {
      if ((config.consumer ?? (name === "client" ? "client" : "server")) !== "server" || !serverRuntime()) {
        return undefined;
      }
      return { resolve: { noExternal: [WASM_RUNTIME] } };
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

      let hadErrorOverlay = false;

      const unsubDeployed = session.onDeployed(() => {
        invalidateVirtuals();
        if (hadErrorOverlay) {
          hadErrorOverlay = false;
          server.hot?.send({ type: "full-reload" });
        }
      });

      const unsubFail = session.onFailed((ev) => {
        hadErrorOverlay = true;
        server.hot?.send({
          type: "error",
          err: {
            plugin: "pactbox",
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

    resolveId(id, importer, resolveOptions) {
      if (id === VIRTUAL_NETWORK_ID) return RESOLVED_NETWORK_ID;
      if (id === VIRTUAL_DEV_WALLET_ID) return RESOLVED_DEV_WALLET_ID;
      const isServerEnv = this?.environment?.config?.consumer === "server" || resolveOptions?.ssr === true;
      if (id === WASM_RUNTIME && isServerEnv && serverRuntime()) {
        return this.resolve(NODE_RUNTIME, importer, { skipSelf: true });
      }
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
          ...(isServerEnv && serverRuntime() && { runtimePkg: NODE_RUNTIME }),
        });
      }
      if (id === RESOLVED_DEV_WALLET_ID) {
        const project = getProject();
        return renderDevWalletModule(
          mode,
          mode === "dev" ? (session?.devJson() ?? readDevJson(project.root)) : null,
          {
            projectRoot: project.root,
            ...(options.devWallet !== undefined ? { devWallet: options.devWallet } : {}),
          },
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
          outputs.push({ file: asset.fileName ?? fileName, content: asset.source ?? "" });
        }
      }
      scanOutputsForDevSecrets(outputs, project.devSecrets);
    },
  };
}
