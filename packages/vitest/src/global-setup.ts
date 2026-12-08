import { type NetworkHost, startHost } from "@pactbox/toolchain";

import { HOST_REGISTRY_KEY, OPTIONS_ENV, type PactboxOptions, type PactboxProvided } from "./types.js";

interface GlobalSetupProject {
  readonly config?: { readonly root?: string };
  provide(key: string, value: unknown): void;
}

interface HostBox {
  [HOST_REGISTRY_KEY]?: {
    readonly host: NetworkHost;
    readonly isolation: PactboxProvided["isolation"];
    readonly homeNamespace?: string;
    pendingRedeploy?: Promise<unknown>;
  };
}

function readOptions(): PactboxOptions {
  const raw = process.env[OPTIONS_ENV];
  if (!raw) return {};
  return JSON.parse(raw) as PactboxOptions;
}

/** Vitest `globalSetup`: deploys the project to the target network and starts the worker host. */
export async function setup(project: GlobalSetupProject): Promise<() => Promise<void>> {
  const options = readOptions();
  const root = options.root ?? project.config?.root ?? process.cwd();
  const host = await startHost({
    root,
    ...(options.network !== undefined && { network: options.network }),
    ...(options.node !== undefined && { node: options.node }),
    ...(options.chains !== undefined && { chains: options.chains }),
  });

  const homeNamespace = options.homeNamespace ?? host.handle.homeNamespace ?? undefined;
  const provided: PactboxProvided = {
    handle: host.handle,
    isolation: options.isolation ?? "test",
    ...(homeNamespace !== undefined && { homeNamespace }),
  };
  project.provide("pactbox", provided);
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
