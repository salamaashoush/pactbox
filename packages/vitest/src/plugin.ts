import { createRequire } from "node:module";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  VIRTUAL_DEV_WALLET_ID,
  VIRTUAL_NETWORK_ID,
  renderTestVirtualDevWallet,
  renderTestVirtualNetwork,
} from "@pact-toolbox/test";

import { HOST_REGISTRY_KEY, OPTIONS_ENV, type PactToolboxOptions } from "./types.js";

const RESOLVED_VIRTUAL_NETWORK_ID = `\0${VIRTUAL_NETWORK_ID}`;
const RESOLVED_VIRTUAL_DEV_WALLET_ID = `\0${VIRTUAL_DEV_WALLET_ID}`;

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
      const shouldAliasNode = !isBrowser && hasNodeRuntime(merged.root ?? process.cwd());
      return {
        ...(shouldAliasNode
          ? {
              resolve: {
                alias: {
                  "@pact-toolbox/wasm": "@pact-toolbox/node",
                },
              },
            }
          : {}),
        test: {
          globalSetup: [globalSetupPath],
          setupFiles: [setupPath],
        },
      };
    },
    resolveId(id: string) {
      if (id === VIRTUAL_NETWORK_ID) return RESOLVED_VIRTUAL_NETWORK_ID;
      if (id === VIRTUAL_DEV_WALLET_ID) return RESOLVED_VIRTUAL_DEV_WALLET_ID;
      return undefined;
    },
    load(id: string) {
      if (id === RESOLVED_VIRTUAL_NETWORK_ID) return renderTestVirtualNetwork();
      if (id === RESOLVED_VIRTUAL_DEV_WALLET_ID) return renderTestVirtualDevWallet();
      return undefined;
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
              const homeNamespace = current.homeNamespace ?? options.homeNamespace;
              ctx.project.provide?.("pactToolbox", {
                handle: current.host.handle,
                isolation: current.isolation ?? options.isolation ?? "test",
                ...(homeNamespace !== undefined && { homeNamespace }),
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
