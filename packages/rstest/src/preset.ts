import { mkdirSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { testTarget, testTimeouts } from "@pact-toolbox/toolchain";
import {
  VIRTUAL_DEV_WALLET_ID,
  VIRTUAL_NETWORK_ID,
  renderTestVirtualDevWallet,
  renderTestVirtualNetwork,
} from "@pact-toolbox/test";

import { OPTIONS_ENV, type PactToolboxRstestOptions, REPORTERS_ENV } from "./types.js";

export type { IsolationMode, PactToolboxRstestOptions } from "./types.js";

function hasNodeRuntime(root?: string): boolean {
  if (root !== undefined) {
    try {
      createRequire(join(root, "package.json")).resolve("@pact-toolbox/node");
      return true;
    } catch {
      // fall through to loader resolution
    }
  }
  try {
    import.meta.resolve("@pact-toolbox/node");
    return true;
  } catch {
    return false;
  }
}

interface RsbuildApiLike {
  modifyEnvironmentConfig?(
    fn: (
      config: { resolve?: { alias?: Record<string, string> } },
      ctx: { readonly name?: string; readonly config?: { readonly output?: { readonly target?: string } } },
    ) => unknown,
  ): void;
  modifyRspackConfig?(
    fn: (config: { resolve?: { alias?: Record<string, string> } }) => unknown,
  ): void;
}

/**
 * Rstest config preset for `defineConfig({ extends: withPactToolbox() })`.
 *
 * Configures `globalSetup` (one shared test-network host), `setupFiles`
 * (per-worker lease + per-test revert + matchers), and an Rsbuild plugin
 * providing `@pact-toolbox/wasm` -> `@pact-toolbox/node` aliasing and the
 * `virtual:pact-toolbox/network` virtual module written to `.pact/rstest/network.mjs`.
 *
 * Note: Rstest 1.0 beta does not yet provide a `onTestsRerun` hook; contract
 * edits in watch mode require restarting the test run until Rstest ships one.
 */
export function withPactToolbox(options: PactToolboxRstestOptions = {}) {
  const merged: PactToolboxRstestOptions = {
    ...options,
    ...testTarget(options.root ?? process.cwd(), options, process.env),
  };
  (process.env as Record<string, string | undefined>)[OPTIONS_ENV] = JSON.stringify(merged);
  const setupPath = fileURLToPath(new URL("./setup.js", import.meta.url));

  const root = options.root ?? process.cwd();
  const virtualDir = join(root, ".pact", "rstest");
  mkdirSync(virtualDir, { recursive: true });
  const virtualNetworkPath = join(virtualDir, "network.mjs");
  const virtualDevWalletPath = join(virtualDir, "dev-wallet.mjs");
  writeFileSync(virtualNetworkPath, renderTestVirtualNetwork());
  writeFileSync(virtualDevWalletPath, renderTestVirtualDevWallet());
  // Rstest loads a global setup file under node_modules as an external
  // whose exports it never sees, so the one it runs is the project's own.
  const globalSetupPath = join(virtualDir, "global-setup.mjs");
  writeFileSync(globalSetupPath, `export { setup, teardown } from "@pact-toolbox/rstest/global-setup";\n`);

  const shouldAliasNode = hasNodeRuntime(root);
  // A preset under `extends`: the project's own timeouts win.
  const timeouts = testTimeouts(root, merged);
  const rsbuildPlugin = {
    name: "pact-toolbox-rstest",
    setup(api: RsbuildApiLike) {
      api.modifyEnvironmentConfig?.((config, ctx) => {
        if (!shouldAliasNode || ctx.config?.output?.target === "web") return config;
        config.resolve ??= {};
        config.resolve.alias = {
          ...config.resolve.alias,
          "@pact-toolbox/wasm": "@pact-toolbox/node",
        };
        return config;
      });
    },
  };

  const reporters = process.env[REPORTERS_ENV];

  return {
    ...(reporters !== undefined && { reporters: JSON.parse(reporters) as unknown[] }),
    globalSetup: [globalSetupPath],
    setupFiles: [setupPath],
    ...(merged.node !== undefined && { pool: { maxWorkers: 1 } }),
    ...timeouts,
    plugins: [rsbuildPlugin],
    tools: {
      rspack: {
        resolve: {
          alias: {
            [VIRTUAL_NETWORK_ID]: virtualNetworkPath,
            [VIRTUAL_DEV_WALLET_ID]: virtualDevWalletPath,
          },
        },
      },
    },
  };
}
