/**
 * Pure, browser-safe virtual module renderers for `virtual:pactbox/network` and
 * `virtual:pactbox/dev-wallet`.
 *
 * Shared by `@pactbox/unplugin` (Vite, Rsbuild, Rspack, webpack, Next.js) and
 * the browser Playground so every template sees the exact same module exports
 * defined in `@pactbox/unplugin/client` whether running under `pact dev` or in
 * the browser.
 */

export interface PublicDevAccountInput {
  readonly name: string;
  readonly account: string;
  readonly publicKey?: string;
  readonly public?: string;
  readonly scheme?: string;
  readonly keysetKey?: string;
}

export interface PublicDevAccountRecord {
  readonly name: string;
  readonly account: string;
  readonly publicKey: string;
  readonly scheme: string;
  readonly keysetKey: string;
}

export interface RenderedNetworkEntry {
  readonly id: string;
  readonly url?: string;
  readonly bindings: Readonly<Record<string, string>>;
  readonly local: boolean;
}

export interface TestWorkerFallback {
  readonly envVar: string;
  readonly testModule: string;
}

export interface RenderVirtualNetworkSourceOptions {
  /** Primary network id (e.g. `"development"`, `"testnet04"`, `"mainnet01"`). */
  readonly id: string;
  /** Primary network URL; omitted when the runtime resolves a well-known public host. */
  readonly url?: string;
  readonly bindings: Readonly<Record<string, string>>;
  readonly local: boolean;
  /** Full map of configured networks from `pact.toml` (defaults to `{ [id]: primary }`). */
  readonly networks?: Readonly<Record<string, RenderedNetworkEntry>>;
  readonly chains: readonly number[];
  readonly namespace: string | null;
  readonly graphql?: string | null;
  readonly explorer?: string | null;
  readonly accounts?: readonly PublicDevAccountInput[];
  /** Whether `onDeployed` subscribes to the active network (true in dev, false in prod). */
  readonly liveDeployEvents: boolean;
  /** Runtime package to import `network` / `onDeployed` from. Defaults to `"@pactbox/wasm"`. */
  readonly runtimePkg?: string;
  /**
   * Optional test-worker hook used by browser playgrounds where pages and test
   * workers share one compiled build: if `process.env[envVar]` is set, delegates
   * every export to `await import(testModule)`.
   */
  readonly testFallback?: TestWorkerFallback;
}

export interface RenderVirtualDevWalletStubOptions {
  readonly endpoint?: string;
  readonly networkId?: string;
}

/**
 * Normalizes development accounts to their public-only representation (never
 * emitting secret keys), filling `scheme` and `keysetKey` consistently.
 */
export function toPublicDevAccounts(
  accounts: readonly PublicDevAccountInput[],
): PublicDevAccountRecord[] {
  return accounts.map((a) => {
    const publicKey = a.publicKey ?? a.public ?? "";
    const scheme = a.scheme ?? "ED25519";
    const keysetKey = a.keysetKey ?? (scheme.startsWith("SLH-DSA") ? `q${publicKey}` : publicKey);
    return {
      name: a.name,
      account: a.account,
      publicKey,
      scheme,
      keysetKey,
    };
  });
}

function networkOptionsObject(entry: RenderedNetworkEntry): Record<string, unknown> {
  return {
    ...(entry.url === undefined ? {} : { url: entry.url }),
    bindings: entry.bindings,
    local: entry.local,
  };
}

/**
 * Renders the ESM source for `virtual:pactbox/network` matching
 * `@pactbox/unplugin/client`.
 */
export function renderVirtualNetworkSource(opts: RenderVirtualNetworkSourceOptions): string {
  const runtimePkg = opts.runtimePkg ?? "@pactbox/wasm";
  const primary: RenderedNetworkEntry = {
    id: opts.id,
    ...(opts.url === undefined ? {} : { url: opts.url }),
    bindings: opts.bindings,
    local: opts.local,
  };
  const networksObj: Record<string, RenderedNetworkEntry> =
    opts.networks !== undefined
      ? { ...opts.networks }
      : {
          [opts.id]: primary,
          ...(opts.local ? { local: primary } : {}),
        };
  const chains = opts.chains.length > 0 ? opts.chains : [0];
  const graphql = opts.graphql ?? null;
  const explorer = opts.explorer ?? null;
  const publicAccounts = toPublicDevAccounts(opts.accounts ?? []);

  if (opts.testFallback !== undefined) {
    const { envVar, testModule } = opts.testFallback;
    return [
      `import { network as createNetwork, onDeployed as subscribeDeployed } from ${JSON.stringify(runtimePkg)};`,
      `const scope = globalThis;`,
      `const tested = scope.process?.env?.[${JSON.stringify(envVar)}] === undefined ? undefined : await import(${JSON.stringify(testModule)});`,
      `const selected = tested === undefined ? createNetwork(${JSON.stringify(primary.id)}, ${JSON.stringify(networkOptionsObject(primary))}) : undefined;`,
      `const configured = Object.fromEntries(Object.entries(${JSON.stringify(networksObj)}).map(([k, v]) => [k, createNetwork(v.id, { ...(v.url === undefined ? {} : { url: v.url }), bindings: v.bindings, local: v.local })]));`,
      `export const network = tested?.network ?? selected;`,
      `export const networks = tested?.networks ?? configured;`,
      `export const chains = tested?.chains ?? ${JSON.stringify(chains)};`,
      `export let namespace = tested === undefined ? ${JSON.stringify(opts.namespace)} : tested.namespace;`,
      `export const graphql = tested?.graphql ?? ${JSON.stringify(graphql)};`,
      `export const explorer = tested?.explorer ?? ${JSON.stringify(explorer)};`,
      `export const accounts = tested?.accounts ?? ${JSON.stringify(publicAccounts)};`,
      `export const onDeployed = (cb) => tested === undefined ? subscribeDeployed(network, cb) : tested.onDeployed(cb);`,
      `if (tested !== undefined) {`,
      `  const { subscribeWorkerSession } = await import("@pactbox/test");`,
      `  subscribeWorkerSession(() => { namespace = tested.namespace; });`,
      `}`,
      "",
    ].join("\n");
  }

  if (opts.liveDeployEvents) {
    return [
      `import { network as createNetwork, onDeployed as subscribeDeployed } from ${JSON.stringify(runtimePkg)};`,
      `export const network = createNetwork(${JSON.stringify(primary.id)}, ${JSON.stringify(networkOptionsObject(primary))});`,
      `export const networks = Object.fromEntries(Object.entries(${JSON.stringify(networksObj)}).map(([k, v]) => [k, createNetwork(v.id, { ...(v.url === undefined ? {} : { url: v.url }), bindings: v.bindings, local: v.local })]));`,
      `export const chains = ${JSON.stringify(chains)};`,
      `export const namespace = ${JSON.stringify(opts.namespace)};`,
      `export const graphql = ${JSON.stringify(graphql)};`,
      `export const explorer = ${JSON.stringify(explorer)};`,
      `export const accounts = ${JSON.stringify(publicAccounts)};`,
      `export const onDeployed = (cb) => subscribeDeployed(network, cb);`,
      "",
    ].join("\n");
  }

  return [
    `import { network as createNetwork } from ${JSON.stringify(runtimePkg)};`,
    `export const network = createNetwork(${JSON.stringify(primary.id)}, ${JSON.stringify(networkOptionsObject(primary))});`,
    `export const networks = Object.fromEntries(Object.entries(${JSON.stringify(networksObj)}).map(([k, v]) => [k, createNetwork(v.id, { ...(v.url === undefined ? {} : { url: v.url }), bindings: v.bindings, local: v.local })]));`,
    `export const chains = ${JSON.stringify(chains)};`,
    `export const namespace = ${JSON.stringify(opts.namespace)};`,
    `export const graphql = ${JSON.stringify(graphql)};`,
    `export const explorer = ${JSON.stringify(explorer)};`,
    `export const accounts = [];`,
    `export const onDeployed = () => () => {};`,
    "",
  ].join("\n");
}

/**
 * Renders the empty/browser-safe stub for `virtual:pactbox/dev-wallet` matching
 * `@pactbox/unplugin/client` without embedding any development secret keys.
 */
export function renderVirtualDevWalletStub(opts: RenderVirtualDevWalletStubOptions = {}): string {
  return [
    `"use client";`,
    `export const devAccounts = [];`,
    `export const devEndpoint = ${JSON.stringify(opts.endpoint ?? "")};`,
    `export const devNetworkId = ${JSON.stringify(opts.networkId ?? "")};`,
    `export const devChains = [];`,
    `export const devExplorer = null;`,
    `export function mountDevWallet() {}`,
    `export function PactDevWallet() { return null; }`,
    "",
  ].join("\n");
}
