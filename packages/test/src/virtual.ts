/**
 * Shared virtual module templates for test runner plugins
 * (`@pact-toolbox/vitest` and `@pact-toolbox/rstest`).
 */

export const VIRTUAL_NETWORK_ID = "virtual:pact-toolbox/network";
export const VIRTUAL_DEV_WALLET_ID = "virtual:pact-toolbox/dev-wallet";

/**
 * Generates ESM source for `virtual:pact-toolbox/network` inside a test worker.
 *
 * Uses live proxies and a live ESM `namespace` binding updated whenever
 * `setActiveWorkerSession` runs so imports resolve against the worker's
 * isolated fork even when imported before `beforeAll`.
 */
export function renderTestVirtualNetwork(): string {
  return [
    `import { getActiveNetwork, getActiveWorkerSession, subscribeWorkerSession } from "@pact-toolbox/test";`,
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
    `export let namespace = getActiveWorkerSession()?.lease.namespace ?? null;`,
    `subscribeWorkerSession((session) => { namespace = session?.lease.namespace ?? null; });`,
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
    "",
  ].join("\n");
}

/**
 * Generates an inert ESM module for `virtual:pact-toolbox/dev-wallet` in tests
 * so app entrypoints importing it never fail to resolve under Vitest/Rstest.
 */
export function renderTestVirtualDevWallet(): string {
  return [
    `"use client";`,
    `export const devAccounts = [];`,
    `export const devEndpoint = "";`,
    `export const devNetworkId = "";`,
    `export function mountDevWallet() {}`,
    `export function PactDevWallet() { return null; }`,
    `export default PactDevWallet;`,
    "",
  ].join("\n");
}
