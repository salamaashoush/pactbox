import { type NetworkHost, startHost } from "@pact-toolbox/toolchain";

import { HOST_ENV, OPTIONS_ENV, type PactToolboxHostEnv, type PactToolboxRstestOptions } from "./types.js";

function readOptions(): PactToolboxRstestOptions {
  const raw = process.env[OPTIONS_ENV];
  if (!raw) return {};
  return JSON.parse(raw) as PactToolboxRstestOptions;
}

let host: NetworkHost | undefined;

/**
 * Rstest `globalSetup`: runs in Rstest's long-lived global setup child process,
 * deploys the project to the target network, and publishes the host handle through
 * `process.env.PACT_TOOLBOX_HOST` (which Rstest forwards to workers). Rstest
 * keeps the child alive only for a file that exports `teardown`; what
 * `setup` returns it ignores.
 */
export async function setup(): Promise<void> {
  const options = readOptions();
  const root = options.root ?? process.cwd();
  host = await startHost({
    root,
    ...(options.network !== undefined && { network: options.network }),
    ...(options.node !== undefined && { node: options.node }),
    ...(options.chains !== undefined && { chains: options.chains }),
  });

  const homeNamespace = options.homeNamespace ?? host.handle.homeNamespace ?? undefined;
  const payload: PactToolboxHostEnv = {
    handle: host.handle,
    isolation: options.isolation ?? "test",
    ...(homeNamespace !== undefined && { homeNamespace }),
  };
  (process.env as Record<string, string | undefined>)[HOST_ENV] = JSON.stringify(payload);
}

export async function teardown(): Promise<void> {
  delete (process.env as Record<string, string | undefined>)[HOST_ENV];
  await host?.close();
  host = undefined;
}
