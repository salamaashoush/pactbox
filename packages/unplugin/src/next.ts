import { join, relative } from "node:path";

import { projectInfo } from "@pact-toolbox/toolchain";

import { scanDirectoryForDevSecrets } from "./scan.js";
import { ensureDevSession } from "./session.js";
import {
  type PactToolboxPluginOptions,
  VIRTUAL_DEV_WALLET_ID,
  VIRTUAL_NETWORK_ID,
} from "./types.js";
import {
  type BundlerNamespace,
  canResolveNodeRuntime,
  createSecretScanPlugin,
  virtualModulePlugins,
  writeGeneratedVirtuals,
} from "./webpack-core.js";

export const PHASE_DEVELOPMENT_SERVER = "phase-development-server";
export const PHASE_PRODUCTION_BUILD = "phase-production-build";
export const PHASE_PRODUCTION_SERVER = "phase-production-server";

export type NextConfigLike = Record<string, unknown> & {
  distDir?: string;
  turbopack?: { resolveAlias?: Record<string, string | Record<string, string>> };
  compiler?: Record<string, unknown> & {
    runAfterProductionCompile?: (meta: { distDir: string; projectDir: string }) => Promise<void> | void;
  };
  webpack?: (
    config: Record<string, unknown>,
    context: { readonly isServer: boolean; readonly dev: boolean; readonly webpack: BundlerNamespace },
  ) => Record<string, unknown>;
};

export type NextConfigInput =
  | NextConfigLike
  | ((phase: string, context: { defaultConfig?: NextConfigLike }) => NextConfigLike | Promise<NextConfigLike>);

/**
 * Next.js wrapper (`@pact-toolbox/unplugin/next`).
 *
 * - Returns Next's phase function and resolves function-valued `nextConfig`.
 * - Decides dev vs prod from Next's `phase === "phase-development-server"`,
 *   never from `NODE_ENV`.
 * - In development, attaches to or spawns `pact dev` (protected by
 *   `.pact/dev.lock` across Next config re-forks) and writes real files under
 *   `.pact/next/` aliased via both `turbopack.resolveAlias` and webpack's
 *   `resolve.alias`.
 * - In production builds, NEVER starts a network, writes production virtual
 *   modules, and scans `.next` output (via both `runAfterProductionCompile`
 *   and webpack `processAssets`) for leaked development secret keys.
 */
export function withPactToolbox(
  nextConfig: NextConfigInput = {},
  options: PactToolboxPluginOptions = {},
): (phase: string, context?: { defaultConfig?: NextConfigLike }) => Promise<NextConfigLike> {
  return async (phase, context = {}) => {
    const resolved: NextConfigLike =
      typeof nextConfig === "function" ? await nextConfig(phase, context) : { ...nextConfig };

    // `next start` (PHASE_PRODUCTION_SERVER) only serves the already-built `.next`
    // output; do not require `PACT_NETWORK` or rewrite virtual modules at runtime.
    if (phase === PHASE_PRODUCTION_SERVER) {
      return resolved;
    }

    const root = options.root ?? process.cwd();
    const project = projectInfo(root);
    const isDev = phase === PHASE_DEVELOPMENT_SERVER;
    const mode: "dev" | "prod" = isDev ? "dev" : "prod";

    let devJson = null;
    let unsubDeployed: (() => void) | null = null;
    if (isDev) {
      const session = await ensureDevSession({ ...options, root: project.root });
      devJson = session.devJson();
      unsubDeployed = session.onDeployed(() => {
        writeGeneratedVirtuals(project, "next", "dev", options, session.devJson());
      });
      if (session.owned) {
        process.once("exit", () => {
          unsubDeployed?.();
          unsubDeployed = null;
          session.killSync();
        });
      } else {
        process.once("exit", () => {
          unsubDeployed?.();
          unsubDeployed = null;
        });
      }
    }

    const { networkPath, devWalletPath } = writeGeneratedVirtuals(project, "next", mode, options, devJson);
    const toRel = (target: string) => {
      const rel = relative(project.root, target).replace(/\\/g, "/");
      return rel.startsWith(".") ? rel : `./${rel}`;
    };
    const relNetwork = toRel(networkPath);
    const relDevWallet = toRel(devWalletPath);
    const hasNode = canResolveNodeRuntime(project.root);

    const existingTurbopack = resolved.turbopack ?? {};
    const existingTurbopackAlias = existingTurbopack.resolveAlias ?? {};
    const turbopackAlias: Record<string, string | Record<string, string>> = {
      ...existingTurbopackAlias,
      [VIRTUAL_NETWORK_ID]: relNetwork,
      [VIRTUAL_DEV_WALLET_ID]: relDevWallet,
      "@pact-toolbox/unplugin/next/dev-wallet": relDevWallet,
      ...(project.codegenRuntime === "wasm" && hasNode
        ? {
            "@pact-toolbox/wasm": {
              node: "@pact-toolbox/node",
              default: "@pact-toolbox/wasm",
            },
          }
        : {}),
    };

    const userWebpack = resolved.webpack;
    const wrappedWebpack: NonNullable<NextConfigLike["webpack"]> = (config, ctx) => {
      const nextCfg = userWebpack ? userWebpack(config, ctx) : config;
      const resolve = (nextCfg.resolve as Record<string, unknown> | undefined) ?? {};
      const existingAlias = resolve.alias;
      const alias =
        existingAlias !== null && typeof existingAlias === "object" && !Array.isArray(existingAlias)
          ? { ...(existingAlias as Record<string, string>) }
          : {};
      alias["@pact-toolbox/unplugin/next/dev-wallet"] = devWalletPath;
      if (ctx.isServer && project.codegenRuntime === "wasm" && hasNode) {
        alias["@pact-toolbox/wasm"] = "@pact-toolbox/node";
      }
      // Generated code and the files importing it name TypeScript modules
      // by their emitted `.js` path, which Next's webpack does not map back.
      const existingExtensionAlias = resolve.extensionAlias as Record<string, readonly string[]> | undefined;
      const extensionAlias = { ".js": [".ts", ".tsx", ".js"], ...existingExtensionAlias };
      nextCfg.resolve = { ...resolve, alias, extensionAlias };

      const plugins: unknown[] = Array.isArray(nextCfg.plugins) ? [...nextCfg.plugins] : [];
      plugins.push(...virtualModulePlugins(ctx.webpack, { networkPath, devWalletPath }));
      if (!isDev) {
        plugins.push(createSecretScanPlugin("pact-toolbox:next:scan", project.devSecrets));
      }
      nextCfg.plugins = plugins;
      return nextCfg;
    };

    const existingCompiler = resolved.compiler ?? {};
    const prevAfterCompile = existingCompiler.runAfterProductionCompile;
    const includeWebpack = userWebpack !== undefined || process.env.TURBOPACK !== "1";

    return {
      ...resolved,
      turbopack: {
        ...existingTurbopack,
        resolveAlias: turbopackAlias,
      },
      ...(includeWebpack && { webpack: wrappedWebpack }),
      ...(!isDev && {
        compiler: {
          ...existingCompiler,
          async runAfterProductionCompile(meta: { distDir: string; projectDir: string }) {
            if (prevAfterCompile) {
              await prevAfterCompile(meta);
            }
            const distPath = meta?.distDir ?? join(project.root, resolved.distDir ?? ".next");
            scanDirectoryForDevSecrets(distPath, project.devSecrets);
          },
        },
      }),
    };
  };
}
