import { fileURLToPath } from "node:url";

import { HOST_REGISTRY_KEY, OPTIONS_ENV, type PactToolboxOptions } from "./types.js";

const VIRTUAL_NETWORK_ID = "virtual:pact-toolbox/network";
const RESOLVED_VIRTUAL_NETWORK_ID = `\0${VIRTUAL_NETWORK_ID}`;

interface HostBox {
  [HOST_REGISTRY_KEY]?: {
    readonly host: {
      readonly handle: unknown;
      redeploy(): Promise<{ readonly changedFiles: readonly string[] }>;
    };
    readonly isolation?: string;
    readonly homeNamespace?: string;
    pendingRedeploy?: Promise<unknown>;
  };
}

interface ViteUserConfig {
  readonly root?: string;
  readonly test?: {
    readonly browser?: { readonly enabled?: boolean };
  };
}

interface VitestProjectLike {
  onTestsRerun?(cb: () => Promise<void> | void): void;
  provide?(key: string, value: unknown): void;
}

interface ConfigureVitestContext {
  readonly project: VitestProjectLike;
  readonly vitest?: {
    readonly server?: {
      readonly watcher?: {
        add(paths: string | readonly string[]): void;
        on(event: string, listener: (file: string) => void): void;
      };
    };
  };
}

/**
 * Vitest / Vite plugin that starts one shared test-network host in global
 * setup, leases an isolated network per worker, reverts state between tests,
 * aliases `@pact-toolbox/wasm` to `@pact-toolbox/node` in Node runs, and
 * resolves `virtual:pact-toolbox/network` to the worker's live network.
 */
export function pactToolbox(options: PactToolboxOptions = {}) {
  const globalSetupPath = fileURLToPath(new URL("./global-setup.js", import.meta.url));
  const setupPath = fileURLToPath(new URL("./setup.js", import.meta.url));

  return {
    name: "pact-toolbox-vitest",
    config(userConfig: ViteUserConfig) {
      const merged: PactToolboxOptions = {
        ...options,
        ...(options.root === undefined && userConfig.root !== undefined ? { root: userConfig.root } : {}),
      };
      process.env[OPTIONS_ENV] = JSON.stringify(merged);
      const isBrowser = userConfig.test?.browser?.enabled === true;
      return {
        ...(isBrowser
          ? {}
          : {
              resolve: {
                alias: {
                  "@pact-toolbox/wasm": "@pact-toolbox/node",
                },
              },
            }),
        test: {
          globalSetup: [globalSetupPath],
          setupFiles: [setupPath],
        },
      };
    },
    resolveId(id: string) {
      if (id === VIRTUAL_NETWORK_ID) return RESOLVED_VIRTUAL_NETWORK_ID;
      return undefined;
    },
    load(id: string) {
      if (id !== RESOLVED_VIRTUAL_NETWORK_ID) return undefined;
      return [
        `import { getActiveNetwork, getActiveWorkerSession } from "@pact-toolbox/test";`,
        `export const network = new Proxy({}, {`,
        `  get(_t, prop) { return Reflect.get(getActiveNetwork(), prop); },`,
        `  has(_t, prop) { return Reflect.has(getActiveNetwork(), prop); },`,
        `  getPrototypeOf() { return Object.getPrototypeOf(getActiveNetwork()); },`,
        `  ownKeys() { return Reflect.ownKeys(getActiveNetwork()); },`,
        `  getOwnPropertyDescriptor(_t, prop) { return Reflect.getOwnPropertyDescriptor(getActiveNetwork(), prop); },`,
        `});`,
        `export const networks = { local: network };`,
        `export const chains = new Proxy([], {`,
        `  get(_t, prop) { return Reflect.get(getActiveWorkerSession()?.lease.chains ?? [], prop); },`,
        `  ownKeys() { return Reflect.ownKeys(getActiveWorkerSession()?.lease.chains ?? []); },`,
        `  getOwnPropertyDescriptor(_t, prop) { return Reflect.getOwnPropertyDescriptor(getActiveWorkerSession()?.lease.chains ?? [], prop); },`,
        `});`,
        `export const namespace = null;`,
        `export const accounts = new Proxy([], {`,
        `  get(_t, prop) {`,
        `    const list = (getActiveWorkerSession()?.lease.accounts ?? []).map((a) => ({ name: a.name, account: a.account, publicKey: a.public }));`,
        `    return Reflect.get(list, prop);`,
        `  },`,
        `  ownKeys() { return Reflect.ownKeys(getActiveWorkerSession()?.lease.accounts ?? []); },`,
        `  getOwnPropertyDescriptor(_t, prop) {`,
        `    const list = (getActiveWorkerSession()?.lease.accounts ?? []).map((a) => ({ name: a.name, account: a.account, publicKey: a.public }));`,
        `    return Reflect.getOwnPropertyDescriptor(list, prop);`,
        `  },`,
        `});`,
        `export const onDeployed = () => () => {};`,
        `export function getNetwork() { return getActiveNetwork(); }`,
        `export default network;`,
      ].join("\n");
    },
    configureVitest(ctx: ConfigureVitestContext) {
      const box = () => (globalThis as HostBox)[HOST_REGISTRY_KEY];
      ctx.project.onTestsRerun?.(async () => {
        const current = box();
        if (current?.pendingRedeploy !== undefined) {
          await current.pendingRedeploy;
        }
      });
      const watcher = ctx.vitest?.server?.watcher;
      if (watcher !== undefined) {
        watcher.add(["**/*.pact", "**/pact.toml"]);
        watcher.on("change", (file: string) => {
          if (!file.endsWith(".pact") && !file.endsWith("pact.toml")) return;
          const current = box();
          if (current === undefined) return;
          const prev = current.pendingRedeploy ?? Promise.resolve();
          const next = prev
            .catch(() => {})
            .then(async () => {
              await current.host.redeploy();
              ctx.project.provide?.("pactToolbox", {
                handle: current.host.handle,
                isolation: current.isolation ?? options.isolation ?? "test",
                homeNamespace: current.homeNamespace ?? options.homeNamespace ?? "home",
              });
            })
            .catch((err: unknown) => {
              console.error(`[pact-toolbox] redeploy failed: ${err instanceof Error ? err.message : String(err)}`);
            })
            .finally(() => {
              if (current.pendingRedeploy === next) {
                delete current.pendingRedeploy;
              }
            });
          current.pendingRedeploy = next;
        });
      }
    },
  };
}
