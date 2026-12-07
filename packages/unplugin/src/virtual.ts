import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import type { ProjectInfo, ProjectNetworkInfo } from "@pact-toolbox/toolchain";

import type { DevJson } from "./types.js";

export interface RenderNetworkOptions {
  readonly mode: "dev" | "prod";
  readonly project: ProjectInfo;
  readonly devJson?: DevJson | null;
  readonly network?: string;
  readonly allowLocal?: boolean;
  /** Runtime package to import `network` / `onDeployed` from. Defaults to `"@pact-toolbox/wasm"`. */
  readonly runtimePkg?: string;
}

export function readDevJson(projectRoot: string): DevJson | null {
  const path = join(projectRoot, ".pact", "dev.json");
  if (!existsSync(path)) return null;
  try {
    return JSON.parse(readFileSync(path, "utf8")) as DevJson;
  } catch {
    return null;
  }
}

export function resolveProductionNetwork(
  project: ProjectInfo,
  networkOption?: string,
  allowLocal = false,
): ProjectNetworkInfo {
  const names = Object.keys(project.networks);
  const chosen = networkOption ?? process.env.PACT_NETWORK;
  if (!chosen) {
    throw new Error(
      `[pact-toolbox] Production build requires a target network. Pass { network } to the plugin or set PACT_NETWORK. Available networks in pact.toml: ${names.join(", ") || "(none)"}`,
    );
  }
  const info = project.networks[chosen];
  if (!info) {
    throw new Error(
      `[pact-toolbox] Unknown network "${chosen}" in pact.toml. Available networks: ${names.join(", ") || "(none)"}`,
    );
  }
  if (info.local && !allowLocal) {
    throw new Error(
      `[pact-toolbox] Refusing to build a production bundle against local network "${chosen}". Pass { allowLocal: true } only for local preview or E2E builds.`,
    );
  }
  return info;
}

/**
 * Generates ESM source for `virtual:pact-toolbox/network`.
 *
 * - In development (`mode: "dev"`): uses `.pact/dev.json` for the active local
 *   network endpoint, chains, and namespace binding, and exposes ONLY the
 *   public half of development accounts (never secret keys).
 * - In production (`mode: "prod"`): validates the target network against
 *   `pact.toml`, excludes local networks unless `allowLocal` is true, and
 *   exports an empty `accounts` list.
 */
export function renderNetworkModule(opts: RenderNetworkOptions): string {
  // Default to the browser-safe WASM runtime; server/SSR environments explicitly
  // pass `runtimePkg: "@pact-toolbox/node"` or alias `@pact-toolbox/wasm`.
  const runtimePkg = opts.runtimePkg ?? "@pact-toolbox/wasm";

  if (opts.mode === "dev") {
    const dev = opts.devJson ?? readDevJson(opts.project.root);
    const localKey =
      opts.network && opts.project.networks[opts.network]
        ? opts.network
        : Object.keys(opts.project.networks).find((k) => opts.project.networks[k]?.local);
    const localEntry = localKey !== undefined ? opts.project.networks[localKey] : undefined;

    const endpoint = dev?.endpoint ?? localEntry?.url ?? "http://127.0.0.1:1848";
    const networkId = dev?.["network-id"] ?? localEntry?.networkId ?? "development";
    const chains = dev?.chains ?? localEntry?.chains ?? [0];
    const namespace = dev?.namespace ?? localEntry?.namespace ?? null;
    const graphql = dev?.graphql ?? null;
    const explorer = dev?.explorer ?? null;
    const bindings: Record<string, string> = { ...(localEntry?.bindings ?? {}) };
    if (opts.project.homeNamespace && namespace) {
      bindings[opts.project.homeNamespace] = namespace;
    }

    // Public half only: never embed development secret keys in virtual:pact-toolbox/network.
    const publicAccounts = (dev?.accounts ?? []).map((a) => {
      const scheme = a.scheme ?? "ED25519";
      const keysetKey = a.keysetKey ?? (scheme.startsWith("SLH-DSA") ? `q${a.public}` : a.public);
      return {
        name: a.name,
        account: a.account,
        publicKey: a.public,
        scheme,
        keysetKey,
      };
    });

    const networksObj: Record<string, unknown> = {};
    for (const [key, entry] of Object.entries(opts.project.networks)) {
      if (key === localKey) {
        networksObj[key] = {
          id: networkId,
          url: endpoint,
          bindings,
          local: true,
        };
      } else {
        networksObj[key] = {
          id: entry.networkId,
          url: entry.url,
          bindings: entry.bindings,
          local: entry.local,
        };
      }
    }

    return [
      `import { network as createNetwork, onDeployed as subscribeDeployed } from ${JSON.stringify(runtimePkg)};`,
      `export const network = createNetwork(${JSON.stringify(networkId)}, ${JSON.stringify({ url: endpoint, bindings, local: true })});`,
      `export const networks = Object.fromEntries(Object.entries(${JSON.stringify(networksObj)}).map(([k, v]) => [k, createNetwork(v.id, { url: v.url, bindings: v.bindings, local: v.local })]));`,
      `export const chains = ${JSON.stringify(chains)};`,
      `export const namespace = ${JSON.stringify(namespace)};`,
      `export const graphql = ${JSON.stringify(graphql)};`,
      `export const explorer = ${JSON.stringify(explorer)};`,
      `export const accounts = ${JSON.stringify(publicAccounts)};`,
      `export const onDeployed = (cb) => subscribeDeployed(network, cb);`,
      "",
    ].join("\n");
  }

  const target = resolveProductionNetwork(opts.project, opts.network, opts.allowLocal ?? false);
  const networksObj: Record<string, unknown> = {};
  for (const [key, entry] of Object.entries(opts.project.networks)) {
    if (entry.local && !(opts.allowLocal ?? false)) continue;
    networksObj[key] = {
      id: entry.networkId,
      url: entry.url,
      bindings: entry.bindings,
      local: entry.local,
    };
  }

  return [
    `import { network as createNetwork } from ${JSON.stringify(runtimePkg)};`,
    `export const network = createNetwork(${JSON.stringify(target.networkId)}, ${JSON.stringify({ url: target.url, bindings: target.bindings, local: target.local })});`,
    `export const networks = Object.fromEntries(Object.entries(${JSON.stringify(networksObj)}).map(([k, v]) => [k, createNetwork(v.id, { url: v.url, bindings: v.bindings, local: v.local })]));`,
    `export const chains = ${JSON.stringify(target.chains)};`,
    `export const namespace = ${JSON.stringify(target.namespace)};`,
    `export const graphql = null;`,
    `export const explorer = null;`,
    `export const accounts = [];`,
    `export const onDeployed = () => () => {};`,
    "",
  ].join("\n");
}

/**
 * Generates ESM source for `virtual:pact-toolbox/dev-wallet`.
 *
 * - In development: holds the local network's development accounts in a
 *   `DevWallet`, announces it as a Kadena provider, and connects to `pact
 *   dev`'s SSE `/dev/events` stream so deploy errors show as a banner.
 * - In production: an empty module that imports nothing, so neither the
 *   development wallet nor its keys can reach a production bundle.
 */
export function renderDevWalletModule(mode: "dev" | "prod", devJson?: DevJson | null): string {
  if (mode === "prod" || !devJson) {
    return [
      `"use client";`,
      `export const devAccounts = [];`,
      `export const devEndpoint = "";`,
      `export const devNetworkId = "";`,
      `export function mountDevWallet() {}`,
      `export function PactDevWallet() { return null; }`,
      "",
    ].join("\n");
  }

  const endpoint = devJson.endpoint.replace(/\/+$/, "");
  // The local network's published development keys: the development wallet
  // signs with them, and the production scan refuses any bundle holding one.
  const accountsPayload = JSON.stringify(
    devJson.accounts.map((a) => ({
      name: a.name,
      account: a.account,
      public: a.public,
      secret: a.secret,
      ...(a.scheme !== undefined ? { scheme: a.scheme } : {}),
      ...(a.keysetKey !== undefined ? { keysetKey: a.keysetKey } : {}),
    })),
  );
  const endpointJson = JSON.stringify(endpoint);
  const networkIdJson = JSON.stringify(devJson["network-id"]);

  return [
    `"use client";`,
    `import { DevWallet } from "@pact-toolbox/dev-wallet";`,
    `import { injectDevWalletProvider } from "@pact-toolbox/wallet-dev";`,
    `export const devAccounts = ${accountsPayload};`,
    `export const devEndpoint = ${endpointJson};`,
    `export const devNetworkId = ${networkIdJson};`,
    `let mounted = false;`,
    `export function mountDevWallet() {`,
    `  if (mounted || typeof window === "undefined" || typeof document === "undefined") return;`,
    `  mounted = true;`,
    `  const wallet = new DevWallet({ local: devNetworkId, settingsStorage: null });`,
    `  let disposed = false;`,
    `  let detachProvider = null;`,
    `  (async () => {`,
    `    try {`,
    `      await wallet.holdDevAccounts(devAccounts);`,
    `      if (disposed) return;`,
    `      detachProvider = injectDevWalletProvider(wallet, { urls: [devEndpoint] });`,
    `    } catch (error) {`,
    `      console.error("[pact-toolbox] development wallet:", error);`,
    `    }`,
    `  })();`,
    `  if (import.meta.hot) {`,
    `    import.meta.hot.dispose(() => { disposed = true; detachProvider?.(); });`,
    `  }`,
    `  if (typeof EventSource === "undefined") return;`,
    `  if (window.__PACT_TOOLBOX_DEV_ES__) {`,
    `    try { window.__PACT_TOOLBOX_DEV_ES__.close(); } catch {}`,
    `  }`,
    `  let banner = null;`,
    `  const appendBanner = (el) => {`,
    `    if (document.body) {`,
    `      document.body.appendChild(el);`,
    `    } else {`,
    `      document.addEventListener("DOMContentLoaded", () => { if (banner === el) document.body?.appendChild(el); }, { once: true });`,
    `    }`,
    `  };`,
    `  const showBanner = (text) => {`,
    `    if (!banner) {`,
    `      banner = document.getElementById("pact-toolbox-dev-banner") || document.createElement("div");`,
    `      banner.id = "pact-toolbox-dev-banner";`,
    `      banner.style.cssText = "position:fixed;left:12px;right:12px;bottom:12px;z-index:2147483647;background:#7f1d1d;color:#fef2f2;padding:12px 16px;border-radius:8px;font:13px/1.4 ui-monospace,SFMono-Regular,Menlo,monospace;white-space:pre-wrap;box-shadow:0 8px 24px rgba(0,0,0,0.35)";`,
    `      if (!banner.parentNode) appendBanner(banner);`,
    `    }`,
    `    banner.textContent = "Pact deploy failed:\\n" + text;`,
    `  };`,
    `  const clearBanner = () => { if (banner) { banner.remove(); banner = null; } };`,
    `  const es = new EventSource(devEndpoint + "/dev/events");`,
    `  window.__PACT_TOOLBOX_DEV_ES__ = es;`,
    `  es.addEventListener("deployed", () => clearBanner());`,
    `  es.addEventListener("failed", (ev) => {`,
    `    try {`,
    `      const data = JSON.parse(ev.data);`,
    `      const loc = data.file ? data.file + (data.line ? ":" + data.line + (data.column ? ":" + data.column : "") : "") + ": " : "";`,
    `      showBanner(loc + (data.message || "deploy failed"));`,
    `    } catch {`,
    `      showBanner(String(ev.data || "deploy failed"));`,
    `    }`,
    `  });`,
    `  if (import.meta.hot) {`,
    `    import.meta.hot.dispose(() => { es.close(); clearBanner(); mounted = false; });`,
    `  }`,
    `}`,
    `if (typeof window !== "undefined") { mountDevWallet(); }`,
    `export function PactDevWallet() {`,
    `  if (typeof window !== "undefined") { mountDevWallet(); }`,
    `  return null;`,
    `}`,
    "",
  ].join("\n");
}
