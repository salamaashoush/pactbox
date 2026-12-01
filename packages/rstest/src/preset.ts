import { fileURLToPath } from "node:url";

import { OPTIONS_ENV, type PactToolboxRstestOptions } from "./types.js";

const VIRTUAL_NETWORK_ID = "virtual:pact-toolbox/network";

const VIRTUAL_NETWORK_SOURCE = [
  `import { getActiveNetwork } from "@pact-toolbox/test";`,
  `export const network = new Proxy({}, {`,
  `  get(_t, prop) { return Reflect.get(getActiveNetwork(), prop); },`,
  `  ownKeys() { return Reflect.ownKeys(getActiveNetwork()); },`,
  `  getOwnPropertyDescriptor(_t, prop) { return Reflect.getOwnPropertyDescriptor(getActiveNetwork(), prop); },`,
  `});`,
  `export const networks = { local: network };`,
  `export function getNetwork() { return getActiveNetwork(); }`,
  `export default network;`,
].join("\n");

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
 * `virtual:pact-toolbox/network` virtual module.
 *
 * Note: Rstest 1.0 beta does not yet provide a `onTestsRerun` hook; contract
 * edits in watch mode require restarting the test run until Rstest ships one.
 */
export function withPactToolbox(options: PactToolboxRstestOptions = {}) {
  (process.env as Record<string, string | undefined>)[OPTIONS_ENV] = JSON.stringify(options);
  const globalSetupPath = fileURLToPath(new URL("./global-setup.js", import.meta.url));
  const setupPath = fileURLToPath(new URL("./setup.js", import.meta.url));

  const rsbuildPlugin = {
    name: "pact-toolbox-rstest",
    setup(api: RsbuildApiLike) {
      api.modifyEnvironmentConfig?.((config, ctx) => {
        if (ctx.config?.output?.target === "web") return config;
        config.resolve ??= {};
        config.resolve.alias = {
          ...config.resolve.alias,
          "@pact-toolbox/wasm": "@pact-toolbox/node",
        };
        return config;
      });
    },
  };

  return {
    globalSetup: [globalSetupPath],
    setupFiles: [setupPath],
    plugins: [rsbuildPlugin],
    tools: {
      rspack: {
        resolve: {
          alias: {
            [VIRTUAL_NETWORK_ID]: `data:text/javascript,${encodeURIComponent(VIRTUAL_NETWORK_SOURCE)}`,
          },
        },
      },
    },
  };
}
