import { type NetworkHost, startHost } from "@pact-toolbox/toolchain";

import { HOST_REGISTRY_KEY, OPTIONS_ENV, type PactToolboxOptions, type PactToolboxProvided } from "./types.js";

interface GlobalSetupProject {
  readonly config?: { readonly root?: string };
  provide(key: string, value: unknown): void;
}

interface HostBox {
  [HOST_REGISTRY_KEY]?: {
    readonly host: NetworkHost;
    readonly isolation: string;
    readonly homeNamespace?: string;
    pendingRedeploy?: Promise<unknown>;
  };
}

function readOptions(): PactToolboxOptions {
  const raw = process.env[OPTIONS_ENV];
  if (!raw) return {};
  return JSON.parse(raw) as PactToolboxOptions;
}

/** Vitest `globalSetup`: deploys the project once in-process and starts the worker host. */
export async function setup(project: GlobalSetupProject): Promise<() => Promise<void>> {
  const options = readOptions();
  const root = options.root ?? project.config?.root ?? process.cwd();
  const host = await startHost({
    root,
    ...(options.network !== undefined && { network: options.network }),
    ...(options.chains !== undefined && { chains: options.chains }),
  });

  const homeNamespace = options.homeNamespace ?? host.handle.homeNamespace ?? undefined;
  const provided: PactToolboxProvided = {
    handle: host.handle,
    isolation: options.isolation ?? "test",
    ...(homeNamespace !== undefined && { homeNamespace }),
  };
  project.provide("pactToolbox", provided);
  (globalThis as HostBox)[HOST_REGISTRY_KEY] = {
    host,
    isolation: provided.isolation,
    ...(homeNamespace !== undefined && { homeNamespace }),
  };

  return async () => {
    delete (globalThis as HostBox)[HOST_REGISTRY_KEY];
    await host.close();
  };
}

export default setup;
