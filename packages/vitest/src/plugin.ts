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

import { HOST_REGISTRY_KEY, OPTIONS_ENV, type PactToolboxOptions, type PactToolboxProvided } from "./types.js";

export type { IsolationMode, PactToolboxOptions } from "./types.js";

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
      readonly handle: PactToolboxProvided["handle"];
      redeploy(): Promise<{ readonly changedFiles: readonly string[] }>;
    };
    readonly isolation: PactToolboxProvided["isolation"];
    readonly homeNamespace?: string;
    pendingRedeploy?: Promise<unknown>;
  };
}

interface ViteUserConfig {
  readonly root?: string;
  readonly test?: {
    readonly browser?: { readonly enabled?: boolean };
    readonly testTimeout?: number;
    readonly hookTimeout?: number;
  };
}

interface VitestProjectLike {
  onTestsRerun?(cb: () => Promise<void> | void): void;
  provide?(key: string, value: unknown): void;
}

interface ConfigureVitestContext {
  readonly project: VitestProjectLike;
  readonly vitest?: {
    globTestSpecifications?(): Promise<readonly unknown[]>;
    rerunTestSpecifications?(specifications: readonly unknown[]): Promise<unknown>;
    readonly server?: {
      readonly watcher?: {
        add(paths: string | readonly string[]): void;
        on(event: string, listener: (file: string) => void): void;
      };
    };
  };
}

/**
 * Vitest / Vite plugin that starts one test-network host in global setup
 * for the target network, leases a network per worker, reverts state
 * between tests where the network takes snapshots, aliases
 * `@pact-toolbox/wasm` to `@pact-toolbox/node` in Node runs, and resolves
 * `virtual:pact-toolbox/network` to the worker's live network. A devnet
 * target is one network every file shares, so files run one at a time.
 */
export function pactToolbox(options: PactToolboxOptions = {}) {
  const globalSetupPath = fileURLToPath(new URL("./global-setup.js", import.meta.url));
  const setupPath = fileURLToPath(new URL("./setup.js", import.meta.url));

  return {
    name: "pact-toolbox-vitest",
    config(userConfig: ViteUserConfig) {
      const root = options.root ?? userConfig.root;
      const merged: PactToolboxOptions = {
        ...options,
        ...(root !== undefined && { root }),
        ...testTarget(root ?? process.cwd(), options, process.env),
      };
      process.env[OPTIONS_ENV] = JSON.stringify(merged);
      const isBrowser = userConfig.test?.browser?.enabled === true;
      const shouldAliasNode = !isBrowser && hasNodeRuntime(merged.root ?? process.cwd());
      const timeouts = testTimeouts(merged.root ?? process.cwd(), merged);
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
          ...(merged.node !== undefined && { fileParallelism: false }),
          ...(timeouts !== undefined && userConfig.test?.testTimeout === undefined && { testTimeout: timeouts.testTimeout }),
          ...(timeouts !== undefined && userConfig.test?.hookTimeout === undefined && { hookTimeout: timeouts.hookTimeout }),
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
          const provide = (redeployError?: string) => {
            const homeNamespace = current.homeNamespace ?? options.homeNamespace;
            const provided: PactToolboxProvided = {
              handle: current.host.handle,
              isolation: current.isolation,
              ...(homeNamespace !== undefined && { homeNamespace }),
              ...(redeployError !== undefined && { redeployError }),
            };
            ctx.project.provide?.("pactToolbox", provided);
          };
          const deployed = prev
            .catch(() => {})
            .then(async () => {
              try {
                const { changedFiles } = await current.host.redeploy();
                provide();
                return changedFiles.length === 0;
              } catch (err: unknown) {
                provide(err instanceof Error ? err.message : String(err));
                return true;
              }
            });
          current.pendingRedeploy = deployed;
          void deployed.then(async (rerunAll) => {
            if (current.pendingRedeploy === deployed) delete current.pendingRedeploy;
            // A changed generated file reruns its importers through Vite's
            // module graph; otherwise nothing the tests import changed, and a
            // failure has to reach the run to be reported.
            const vitest = ctx.vitest;
            if (!rerunAll || vitest?.globTestSpecifications === undefined) return;
            await vitest.rerunTestSpecifications?.(await vitest.globTestSpecifications());
          });
        });
      }
    },
  };
}
