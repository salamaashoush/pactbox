import { existsSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";

import type { ProjectInfo, ProjectNetworkInfo } from "@pactbox/toolchain";

import {
  type RenderedNetworkEntry,
  renderVirtualDevWalletStub,
  renderVirtualNetworkSource,
} from "./render.js";
import type { DevJson, DevWalletPluginOptions } from "./types.js";

export interface RenderNetworkOptions {
  readonly mode: "dev" | "prod";
  readonly project: ProjectInfo;
  readonly devJson?: DevJson | null;
  readonly network?: string;
  readonly allowLocal?: boolean;
  /** Runtime package to import `network` / `onDeployed` from. Defaults to `"@pactbox/wasm"`. */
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
      `[pactbox] Production build requires a target network. Pass { network } to the plugin or set PACT_NETWORK. Available networks in pact.toml: ${names.join(", ") || "(none)"}`,
    );
  }
  const info = project.networks[chosen];
  if (!info) {
    throw new Error(
      `[pactbox] Unknown network "${chosen}" in pact.toml. Available networks: ${names.join(", ") || "(none)"}`,
    );
  }
  if (info.local && !allowLocal) {
    throw new Error(
      `[pactbox] Refusing to build a production bundle against local network "${chosen}". Pass { allowLocal: true } only for local preview or E2E builds.`,
    );
  }
  return info;
}

/**
 * Generates ESM source for `virtual:pactbox/network`.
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
  // pass `runtimePkg: "@pactbox/node"` or alias `@pactbox/wasm`.
  const runtimePkg = opts.runtimePkg ?? "@pactbox/wasm";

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

    const networksObj: Record<string, RenderedNetworkEntry> = {};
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

    return renderVirtualNetworkSource({
      id: networkId,
      url: endpoint,
      bindings,
      local: true,
      networks: networksObj,
      chains,
      namespace,
      graphql,
      explorer,
      accounts: dev?.accounts ?? [],
      liveDeployEvents: true,
      runtimePkg,
    });
  }

  const target = resolveProductionNetwork(opts.project, opts.network, opts.allowLocal ?? false);
  const networksObj: Record<string, RenderedNetworkEntry> = {};
  for (const [key, entry] of Object.entries(opts.project.networks)) {
    if (entry.local && !(opts.allowLocal ?? false)) continue;
    networksObj[key] = {
      id: entry.networkId,
      url: entry.url,
      bindings: entry.bindings,
      local: entry.local,
    };
  }

  return renderVirtualNetworkSource({
    id: target.networkId,
    url: target.url,
    bindings: target.bindings,
    local: target.local,
    networks: networksObj,
    chains: target.chains,
    namespace: target.namespace,
    graphql: null,
    explorer: null,
    accounts: [],
    liveDeployEvents: false,
    runtimePkg,
  });
}

export interface RenderDevWalletOptions {
  /** Project root used to detect whether `@pactbox/wallet-ui` and `@pactbox/wasm` are installed. */
  readonly projectRoot?: string;
  /** Plugin `devWallet` configuration (`true`, `false`, or `{ interactive, overlay }`). */
  readonly devWallet?: boolean | DevWalletPluginOptions;
  /** Override `@pactbox/wallet-ui/dev` availability detection (defaults to resolving from `projectRoot`). */
  readonly hasWalletUi?: boolean;
  /** Override `@pactbox/wasm` availability detection (defaults to resolving from `projectRoot`). */
  readonly hasRuntime?: boolean;
}

function canResolveFromProject(specifier: string, projectRoot?: string): boolean {
  if (projectRoot === undefined) return false;
  try {
    createRequire(join(projectRoot, "package.json")).resolve(specifier);
    return true;
  } catch {
    return false;
  }
}

/**
 * Generates ESM source for `virtual:pactbox/dev-wallet`.
 *
 * - In development: holds the local network's development accounts in a
 *   `DevWallet`, mounts the Shadow DOM approval dialogs and floating Dev Wallet
 *   drawer (when `@pactbox/wallet-ui` is installed), announces it as a Kadena
 *   provider, and connects to `pact dev`'s SSE `/dev/events` stream so deploy
 *   errors show as a banner.
 * - In production: an empty module that imports nothing, so neither the
 *   development wallet nor its keys can reach a production bundle.
 */
export function renderDevWalletModule(
  mode: "dev" | "prod",
  devJson?: DevJson | null,
  options: RenderDevWalletOptions = {},
): string {
  if (mode === "prod" || !devJson || options.devWallet === false) {
    return renderVirtualDevWalletStub();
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
  const chainsJson = JSON.stringify(devJson.chains.length > 0 ? devJson.chains : [0]);
  const explorerJson = JSON.stringify(devJson.explorer ?? null);

  const cfg = typeof options.devWallet === "object" && options.devWallet !== null ? options.devWallet : {};
  const interactive = cfg.interactive !== false;
  const showOverlay = cfg.overlay !== false;
  const hasWalletUi =
    options.hasWalletUi ?? canResolveFromProject("@pactbox/wallet-ui/dev", options.projectRoot);
  const hasRuntime =
    options.hasRuntime ?? canResolveFromProject("@pactbox/wasm", options.projectRoot);
  const useUi = hasWalletUi && (interactive || showOverlay);

  const walletInitLines = useUi
    ? [
        `  const wallet = new DevWallet({ local: devNetworkId });`,
        `  let disposed = false;`,
        `  let detachProvider = null;`,
        `  let overlayHandle = null;`,
        `  (async () => {`,
        `    try {`,
        `      await wallet.holdDevAccounts(devAccounts);`,
        `      if (disposed) return;`,
        `      const ui = await import("@pactbox/wallet-ui/dev");`,
        `      if (disposed) return;`,
        ...(hasRuntime
          ? [
              `      let rpc = {};`,
              `      try {`,
              `        const rt = await import("@pactbox/wasm");`,
              `        if (disposed) return;`,
              `        const net = rt.network(devNetworkId, { url: devEndpoint, local: true });`,
              `        const internalAdapter = devWalletAdapter(wallet, { runtime: rt });`,
              `        const acctClient = rt.accounts(net, {`,
              `          sign: async (cmd) => {`,
              `            const [signed] = await internalAdapter.sign([cmd]);`,
              `            if (!signed) throw new Error("Dev wallet did not return a signed command");`,
              `            return signed;`,
              `          },`,
              `        });`,
              `        const chainStrings = devChains.map(String);`,
              `        rpc = {`,
              `          readBalance: async (account, chain) => {`,
              `            const rows = await acctClient.details(account, [String(chain)]);`,
              `            return rows[0]?.details?.balance ?? null;`,
              `          },`,
              `          balances: async (names) => {`,
              `            const entries = await Promise.all(`,
              `              names.map(async (name) => {`,
              `                try {`,
              `                  const rows = await acctClient.details(name, chainStrings);`,
              `                  return [name, rows.map((r) => r.details?.balance ?? null)];`,
              `                } catch {`,
              `                  return [name, chainStrings.map(() => null)];`,
              `                }`,
              `              }),`,
              `            );`,
              `            return new Map(entries);`,
              `          },`,
              `          fund: async (req) => {`,
              `            const res = await acctClient.fund(req.account, {`,
              `              chain: String(req.chain),`,
              `              amount: rt.decimal(req.amount),`,
              `              ...(req.keys.length > 0 ? { guard: rt.keyset(req.keys) } : {}),`,
              `            });`,
              `            if (res.result.status !== "success") {`,
              `              throw new Error(res.result.error.message || "Funding failed");`,
              `            }`,
              `          },`,
              `          transfer: async (req) => {`,
              `            const held = wallet.held.find((k) => k.keysetKey === req.fromKey || k.public === req.fromKey);`,
              `            const publicKey = held && held.scheme === "ED448" ? held.public : req.fromKey;`,
              `            const res = await acctClient.transfer({`,
              `              from: req.from,`,
              `              publicKey,`,
              `              to: req.to,`,
              `              amount: rt.decimal(req.amount),`,
              `              chain: String(req.chain),`,
              `            });`,
              `            if (res.result.status !== "success") {`,
              `              throw new Error(res.result.error.message || "Transfer failed");`,
              `            }`,
              `          },`,
              `        };`,
              `      } catch (err) {`,
              `        console.warn("[pactbox] dev wallet balances/faucet unavailable:", err);`,
              `      }`,
            ]
          : [`      const rpc = {};`]),
        `      overlayHandle = ui.mountDevWalletOverlay({`,
        `        wallet,`,
        `        accounts: devAccounts,`,
        `        endpoint: devEndpoint,`,
        `        networkId: devNetworkId,`,
        `        chains: devChains,`,
        `        explorer: devExplorer,`,
        `        interactive: ${JSON.stringify(interactive)},`,
        `        overlay: ${JSON.stringify(showOverlay)},`,
        `        ...rpc,`,
        `      });`,
        `      const provider = createDevWalletProvider(wallet, {`,
        `        urls: [devEndpoint],`,
        `        network: { networkId: devNetworkId, urls: [devEndpoint], chainId: devChains[0] ?? 0 },`,
        `        ...overlayHandle.providerOptions,`,
        `      });`,
        `      overlayHandle.bindProvider(provider);`,
        `      detachProvider = injectDevWalletProvider(provider, { urls: [devEndpoint] });`,
        `    } catch (error) {`,
        `      console.error("[pactbox] development wallet:", error);`,
        `    }`,
        `  })();`,
        `  if (import.meta.hot) {`,
        `    import.meta.hot.dispose(() => { disposed = true; overlayHandle?.dispose(); detachProvider?.(); wallet.destroy(); });`,
        `  }`,
      ]
    : [
        `  const wallet = new DevWallet({ local: devNetworkId, settingsStorage: null });`,
        `  let disposed = false;`,
        `  let detachProvider = null;`,
        `  (async () => {`,
        `    try {`,
        `      await wallet.holdDevAccounts(devAccounts);`,
        `      if (disposed) return;`,
        `      detachProvider = injectDevWalletProvider(wallet, { urls: [devEndpoint] });`,
        `    } catch (error) {`,
        `      console.error("[pactbox] development wallet:", error);`,
        `    }`,
        `  })();`,
        `  if (import.meta.hot) {`,
        `    import.meta.hot.dispose(() => { disposed = true; detachProvider?.(); wallet.destroy(); });`,
        `  }`,
      ];

  const walletDevImports = useUi
    ? `import { createDevWalletProvider, devWalletAdapter, injectDevWalletProvider } from "@pactbox/wallet-dev";`
    : `import { injectDevWalletProvider } from "@pactbox/wallet-dev";`;

  return [
    `"use client";`,
    `import { DevWallet } from "@pactbox/dev-wallet";`,
    walletDevImports,
    `export const devAccounts = ${accountsPayload};`,
    `export const devEndpoint = ${endpointJson};`,
    `export const devNetworkId = ${networkIdJson};`,
    `export const devChains = ${chainsJson};`,
    `export const devExplorer = ${explorerJson};`,
    `let mounted = false;`,
    `export function mountDevWallet() {`,
    `  if (mounted || typeof window === "undefined" || typeof document === "undefined") return;`,
    `  mounted = true;`,
    ...walletInitLines,
    `  if (typeof EventSource === "undefined") return;`,
    `  if (window.__PACTBOX_DEV_ES__) {`,
    `    try { window.__PACTBOX_DEV_ES__.close(); } catch {}`,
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
    `      banner = document.getElementById("pactbox-dev-banner") || document.createElement("div");`,
    `      banner.id = "pactbox-dev-banner";`,
    `      banner.style.cssText = "position:fixed;left:12px;right:12px;bottom:12px;z-index:2147483647;background:#7f1d1d;color:#fef2f2;padding:12px 16px;border-radius:8px;font:13px/1.4 ui-monospace,SFMono-Regular,Menlo,monospace;white-space:pre-wrap;box-shadow:0 8px 24px rgba(0,0,0,0.35)";`,
    `      if (!banner.parentNode) appendBanner(banner);`,
    `    }`,
    `    banner.textContent = "Pact deploy failed:\\n" + text;`,
    `  };`,
    `  const clearBanner = () => { if (banner) { banner.remove(); banner = null; } };`,
    `  const es = new EventSource(devEndpoint + "/dev/events");`,
    `  window.__PACTBOX_DEV_ES__ = es;`,
    `  es.addEventListener("deployed", () => { clearBanner(); ${useUi ? "overlayHandle?.bumpVersion();" : ""} });`,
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
