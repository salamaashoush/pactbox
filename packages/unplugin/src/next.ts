import { join, relative } from "node:path";

import { projectInfo } from "@pact-toolbox/toolchain";

import { type OutputFile, scanDirectoryForDevSecrets, scanOutputsForDevSecrets } from "./scan.js";
import { ensureDevSession } from "./session.js";
import {
  type PactToolboxPluginOptions,
  VIRTUAL_DEV_WALLET_ID,
  VIRTUAL_NETWORK_ID,
} from "./types.js";
import { type CompilationLike, type CompilerLike, writeGeneratedVirtuals } from "./webpack-core.js";

export const PHASE_DEVELOPMENT_SERVER = "phase-development-server";
export const PHASE_PRODUCTION_BUILD = "phase-production-build";

export type NextConfigLike = Record<string, unknown> & {
  distDir?: string;
  turbopack?: { resolveAlias?: Record<string, string | Record<string, string>> };
  compiler?: Record<string, unknown> & {
    runAfterProductionCompile?: (meta: { distDir: string; projectDir: string }) => Promise<void> | void;
  };
  webpack?: (config: Record<string, unknown>, context: { isServer: boolean; dev: boolean }) => Record<string, unknown>;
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

    const root = options.root ?? process.cwd();
    const project = projectInfo(root);
    const isDev = phase === PHASE_DEVELOPMENT_SERVER;
    const mode: "dev" | "prod" = isDev ? "dev" : "prod";

    let devJson = null;
    if (isDev) {
      const session = await ensureDevSession({ ...options, root: project.root });
      devJson = session.devJson();
    }

    const { networkPath, devWalletPath } = writeGeneratedVirtuals(project, "next", mode, options, devJson);
    const relNetwork = `./${relative(project.root, networkPath).replace(/\\/g, "/")}`;
    const relDevWallet = `./${relative(project.root, devWalletPath).replace(/\\/g, "/")}`;

    const existingTurbopack = resolved.turbopack ?? {};
    const existingTurbopackAlias = existingTurbopack.resolveAlias ?? {};
    const turbopackAlias: Record<string, string | Record<string, string>> = {
      ...existingTurbopackAlias,
      [VIRTUAL_NETWORK_ID]: relNetwork,
      [VIRTUAL_DEV_WALLET_ID]: relDevWallet,
      "@pact-toolbox/unplugin/next/dev-wallet": relDevWallet,
    };

    const userWebpack = resolved.webpack;
    const wrappedWebpack: NonNullable<NextConfigLike["webpack"]> = (config, ctx) => {
      const nextCfg = userWebpack ? userWebpack(config, ctx) : config;
      const resolve = (nextCfg.resolve as Record<string, unknown> | undefined) ?? {};
      const alias = { ...((resolve.alias as Record<string, string> | undefined) ?? {}) };
      alias[VIRTUAL_NETWORK_ID] = networkPath;
      alias[VIRTUAL_DEV_WALLET_ID] = devWalletPath;
      alias["@pact-toolbox/unplugin/next/dev-wallet"] = devWalletPath;
      if (ctx.isServer && project.codegenRuntime === "wasm") {
        alias["@pact-toolbox/wasm"] = "@pact-toolbox/node";
      }
      nextCfg.resolve = { ...resolve, alias };

      if (!isDev) {
        const plugins = Array.isArray(nextCfg.plugins) ? [...nextCfg.plugins] : [];
        plugins.push({
          name: "pact-toolbox:next:scan",
          apply(compiler: CompilerLike) {
            compiler.hooks.thisCompilation?.tap("pact-toolbox:next:scan", (compilation: CompilationLike) => {
              compilation.hooks?.processAssets?.tap(
                { name: "pact-toolbox:next:scan" },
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
        nextCfg.plugins = plugins;
      }
      return nextCfg;
    };

    const existingCompiler = resolved.compiler ?? {};
    const prevAfterCompile = existingCompiler.runAfterProductionCompile;

    return {
      ...resolved,
      turbopack: {
        ...existingTurbopack,
        resolveAlias: turbopackAlias,
      },
      webpack: wrappedWebpack,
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

export default withPactToolbox;
