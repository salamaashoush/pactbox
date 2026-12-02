import { Button, IconButton, InlineAlert, Stack, Text } from "@barqjs/arc";
import { Show, createEffect, createSignal, onCleanup } from "@barqjs/core";
import { layer } from "@barqjs/css";
import { Globe } from "@barqjs/lucide/icons/globe";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Rocket } from "@barqjs/lucide/icons/rocket";
import * as DevWalletMod from "@pact-toolbox/dev-wallet";
import * as WalletMod from "@pact-toolbox/wallet";
import * as WalletChainweaverMod from "@pact-toolbox/wallet-chainweaver";
import * as WalletDevMod from "@pact-toolbox/wallet-dev";
import * as WalletEckoMod from "@pact-toolbox/wallet-ecko";
import * as WasmMod from "@pact-toolbox/wasm";
import * as ReactMod from "react";
import * as ReactDomMod from "react-dom";
import * as ReactDomClientMod from "react-dom/client";
import * as JsxRuntimeMod from "react/jsx-runtime";

import type { DevAccount, Files } from "../pact/protocol.ts";
import { bundleWorkspaceApp } from "../preview/bundler.ts";

export interface PreviewSessionBridge {
  localRaw(chain: number, body: string, preflight: boolean, skipSignatures: boolean): Promise<Record<string, unknown>>;
  sendRaw(chain: number, body: string): Promise<Record<string, unknown>>;
  poll(chain: number, keys: string[]): Promise<Record<string, unknown>>;
}

export interface PreviewPaneProps {
  readonly projectName: string;
  readonly entry: string;
  readonly files: () => Files;
  readonly version: number;
  readonly deployVersion: number;
  readonly networkId: string;
  readonly networkUrl?: string;
  readonly isLocal?: boolean;
  readonly chains: readonly number[];
  readonly namespace: string | null;
  readonly accounts: readonly DevAccount[];
  readonly bridge: PreviewSessionBridge;
  readonly walletBridge?: WalletDevMod.DevWalletBridgeHandle;
  readonly onChainMutated?: () => void;
  readonly onRemoteSend?: (chain: number, body: string, sendResult: Record<string, unknown>) => void;
  readonly onDeploy?: () => void;
  readonly onUpgradeTemplate?: () => void;
}

const PREVIEW_ORIGIN = "https://playground.local";

function makeBridgedFetch(
  bridge: PreviewSessionBridge,
  onMutated?: () => void,
  onRemoteSend?: (chain: number, body: string, sendResult: Record<string, unknown>) => void,
): WasmMod.Fetch {
  return async (url: string, init: RequestInit): Promise<Response> => {
    const parsed = new URL(url, PREVIEW_ORIGIN);
    const match = /\/chainweb\/0\.0\/[^/]+\/chain\/(\d+)\/pact\/api\/v1\/(local|send|poll|listen)$/.exec(
      parsed.pathname,
    );
    // Real testnet/mainnet/custom node URLs go straight over standard fetch(),
    // while recording `/send` submissions so Playground tracks them in Transactions & refreshes balances.
    if (parsed.origin !== PREVIEW_ORIGIN) {
      const response = await fetch(url, init);
      if (match && match[2] === "send" && response.ok) {
        const chain = Number(match[1]);
        const bodyText = typeof init.body === "string" ? init.body : "";
        void response
          .clone()
          .json()
          .then((data: unknown) => {
            if (data && typeof data === "object") {
              onRemoteSend?.(chain, bodyText, data as Record<string, unknown>);
            }
            onMutated?.();
          })
          .catch(() => {
            onMutated?.();
          });
      }
      return response;
    }
    if (!match) {
      return fetch(url, init);
    }
    const chain = Number(match[1]);
    const endpoint = match[2]!;
    const bodyText = typeof init.body === "string" ? init.body : "";

    try {
      let data: Record<string, unknown>;
      if (endpoint === "local") {
        const preflight = parsed.searchParams.get("preflight") !== "false";
        const skipSigs = parsed.searchParams.get("signatureVerification") === "false";
        data = await bridge.localRaw(chain, bodyText, preflight, skipSigs);
      } else if (endpoint === "send") {
        data = await bridge.sendRaw(chain, bodyText);
        onMutated?.();
      } else if (endpoint === "poll") {
        const req = JSON.parse(bodyText || "{}") as { requestKeys?: string[] };
        data = await bridge.poll(chain, req.requestKeys ?? []);
      } else {
        // /listen
        const req = JSON.parse(bodyText || "{}") as { listen?: string };
        const key = req.listen ?? "";
        const polled = await bridge.poll(chain, key ? [key] : []);
        const found = key ? (polled[key] as Record<string, unknown> | undefined) : undefined;
        data = found ?? { error: "request key not found" };
      }

      if ("error" in data && typeof data.error === "string") {
        return new Response(data.error, {
          status: 400,
          headers: { "content-type": "text/plain" },
        });
      }
      return new Response(JSON.stringify(data), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    } catch (err) {
      return new Response(err instanceof Error ? err.message : String(err), {
        status: 500,
        headers: { "content-type": "text/plain" },
      });
    }
  };
}

interface PreviewSdkHost {
  react: typeof ReactMod;
  reactDom: typeof ReactDomMod;
  reactDomClient: typeof ReactDomClientMod;
  jsxRuntime: typeof JsxRuntimeMod;
  wasm: typeof WasmMod;
  wallet: typeof WalletMod;
  walletDev: typeof WalletDevMod;
  walletEcko: typeof WalletEckoMod;
  walletChainweaver: typeof WalletChainweaverMod;
  devWallet: typeof DevWalletMod;
  injectProviderInto: (targetWindow: Window) => () => void;
  getVirtualNetwork: () => {
    network: WasmMod.Network;
    networks: Readonly<Record<string, WasmMod.Network>>;
    chains: readonly number[];
    namespace: string | null;
    accounts: readonly { name: string; account: string; publicKey: string }[];
    onDeployed: (cb: (event: { revision: number; modules: readonly string[] }) => void) => () => void;
  };
}

declare global {
  interface Window {
    __PACT_PREVIEW_SDK__?: PreviewSdkHost;
  }
}

const ui = layer("playground-preview");
const s = {
  root: ui({
    display: "flex",
    flexDirection: "column",
    flex: "1 1 0",
    blockSize: "100%",
    inlineSize: "100%",
    minBlockSize: 0,
    minInlineSize: 0,
    backgroundColor: "var(--background)",
  }),
  bar: ui({
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "calc(var(--spacing) * 2)",
    blockSize: "2rem",
    paddingInline: "calc(var(--spacing) * 2.5)",
    borderBlockEnd: "1px solid var(--border)",
    backgroundColor: "var(--sunken)",
    flexShrink: 0,
  }),
  urlPill: ui({
    display: "inline-flex",
    alignItems: "center",
    gap: "calc(var(--spacing) * 1.5)",
    blockSize: "1.375rem",
    paddingInline: "0.5rem",
    borderRadius: "var(--radius-sm)",
    border: "1px solid var(--border)",
    backgroundColor: "var(--background)",
    fontSize: "0.71875rem",
    fontFamily: "var(--font-mono)",
    color: "var(--muted-foreground)",
    minWidth: 0,
    maxInlineSize: "100%",
  }),
  urlIcon: ui({
    flexShrink: 0,
  }),
  urlText: ui({
    minWidth: 0,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  }),
  actions: ui({
    display: "inline-flex",
    alignItems: "center",
    gap: "calc(var(--spacing) * 1)",
    flexShrink: 0,
  }),
  stage: ui({
    position: "relative",
    flex: "1 1 0",
    minBlockSize: 0,
    display: "flex",
    flexDirection: "column",
  }),
  frame: ui({
    border: "none",
    flex: "1 1 0",
    inlineSize: "100%",
    blockSize: "100%",
    backgroundColor: "var(--background)",
  }),
  overlay: ui({
    padding: "calc(var(--spacing) * 4)",
    overflow: "auto",
    flex: "1 1 0",
  }),
  errPre: ui({
    fontFamily: "var(--font-mono)",
    fontSize: "0.75rem",
    whiteSpace: "pre-wrap",
    margin: 0,
  }),
};

function buildSrcDoc(js: string, css: string, title: string, isDark: boolean): string {
  const safeJs = js.replace(/<\/script>/gi, "<\\/script>");
  const safeCss = css.replace(/<\/style>/gi, "<\\/style>");
  return `<!doctype html>
<html lang="en" class="${isDark ? "dark" : "light"}">
<head>
  <meta charset="UTF-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>${title.replace(/</g, "&lt;")}</title>
  <style>
    :root {
      color-scheme: light;
      --dapp-bg: #ffffff;
      --dapp-surface: #f8fafc;
      --dapp-surface-2: #f1f5f9;
      --dapp-border: #e4e4e7;
      --dapp-fg: #09090b;
      --dapp-muted: #71717a;
      --dapp-accent: #2563eb;
      --dapp-accent-fg: #ffffff;
      --dapp-err-bg: #fef2f2;
      --dapp-err-fg: #991b1b;
      --dapp-err-border: #fecaca;
    }
    html.dark {
      color-scheme: dark;
      --dapp-bg: #09090b;
      --dapp-surface: #121215;
      --dapp-surface-2: #18181b;
      --dapp-border: #27272a;
      --dapp-fg: #fafafa;
      --dapp-muted: #a1a1aa;
      --dapp-accent: #3b82f6;
      --dapp-accent-fg: #ffffff;
      --dapp-err-bg: #450a0a;
      --dapp-err-fg: #fecaca;
      --dapp-err-border: #991b1b;
    }
    html, body {
      margin: 0;
      padding: 0;
      min-height: 100%;
      background: var(--dapp-bg);
      color: var(--dapp-fg);
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
      -webkit-font-smoothing: antialiased;
    }
    ${safeCss}
  </style>
</head>
<body>
  <div id="root"></div>
  <div id="app"></div>
  <script type="module">
    const syncParentTheme = () => {
      try {
        const dark = window.parent.document.documentElement.classList.contains("dark");
        document.documentElement.classList.toggle("dark", dark);
        document.documentElement.classList.toggle("light", !dark);
      } catch {}
    };
    syncParentTheme();
    try {
      const obs = new MutationObserver(syncParentTheme);
      obs.observe(window.parent.document.documentElement, { attributes: true, attributeFilter: ["class"] });
      window.addEventListener("unload", () => obs.disconnect());
    } catch {}
    // Inject the Playground Dev Wallet via the standard Kadena provider protocol
    // (window.kadena + EIP-6963-style kadena:announceProvider / kadena:requestProvider)
    // over a dedicated host-paired channel BEFORE the dApp initializes its WalletRegistry.
    const detachProvider = window.parent.__PACT_PREVIEW_SDK__.injectProviderInto(window);
    window.addEventListener("unload", () => { try { detachProvider(); } catch {} });
    window.addEventListener("error", (ev) => {
      const box = document.createElement("pre");
      box.style.cssText = "margin:16px;padding:12px;border-radius:8px;background:var(--dapp-err-bg);color:var(--dapp-err-fg);border:1px solid var(--dapp-err-border);font:12px/1.4 ui-monospace,monospace;white-space:pre-wrap";
      box.textContent = "Runtime error: " + (ev.error?.stack || ev.message || String(ev));
      document.body.prepend(box);
    });
    window.addEventListener("unhandledrejection", (ev) => {
      const box = document.createElement("pre");
      box.style.cssText = "margin:16px;padding:12px;border-radius:8px;background:var(--dapp-err-bg);color:var(--dapp-err-fg);border:1px solid var(--dapp-err-border);font:12px/1.4 ui-monospace,monospace;white-space:pre-wrap";
      box.textContent = "Unhandled rejection: " + (ev.reason?.stack || ev.reason?.message || String(ev.reason));
      document.body.prepend(box);
    });
    ${safeJs}
  </script>
</body>
</html>`;
}

export function PreviewPane(props: PreviewPaneProps) {
  const [srcDoc, setSrcDoc] = createSignal<string>("");
  const [error, setError] = createSignal<string | null>(null);
  const [building, setBuilding] = createSignal<boolean>(false);
  const [reloadTick, setReloadTick] = createSignal<number>(0);

  const deploySubscribers = new Set<(ev: { revision: number; modules: readonly string[] }) => void>();

  // Install the shared SDK bridge on the host window so the same-origin preview
  // iframe reuses the Playground's live WASM runtime, Chainweb session, and wallets.
  function installHostSdk(): void {
    const bridgedFetch = makeBridgedFetch(props.bridge, props.onChainMutated, props.onRemoteSend);
    const patchedWasm: typeof WasmMod = {
      ...WasmMod,
      createClient(net, opts) {
        return WasmMod.createClient(net, { ...opts, fetch: opts?.fetch ?? bridgedFetch });
      },
      accounts(net, opts) {
        return WasmMod.accounts(net, { ...opts, fetch: opts?.fetch ?? bridgedFetch });
      },
    };
    const patchedWalletDev: typeof WalletDevMod = {
      ...WalletDevMod,
      playgroundWallet(opts) {
        return WalletDevMod.playgroundWallet({ runtime: patchedWasm, ...opts });
      },
      devWalletAdapter(dw, opts) {
        return WalletDevMod.devWalletAdapter(dw, { runtime: patchedWasm, ...opts });
      },
    };
    const patchedWalletEcko: typeof WalletEckoMod = {
      ...WalletEckoMod,
      eckoWallet(opts) {
        return WalletEckoMod.eckoWallet({ runtime: patchedWasm, ...opts });
      },
    };
    window.__PACT_PREVIEW_SDK__ = {
      react: ReactMod,
      reactDom: ReactDomMod,
      reactDomClient: ReactDomClientMod,
      jsxRuntime: JsxRuntimeMod,
      wasm: patchedWasm,
      wallet: WalletMod,
      walletDev: patchedWalletDev,
      walletEcko: patchedWalletEcko,
      walletChainweaver: WalletChainweaverMod,
      devWallet: DevWalletMod,
      injectProviderInto: (targetWindow: Window) => {
        // Never inject Playground Dev Wallet on mainnet01 (mainnet requires an external wallet).
        if (props.networkId === "mainnet01" || props.walletBridge === undefined) {
          return () => {};
        }
        const pair = WalletDevMod.createTransportPair();
        const detachPeer = props.walletBridge.attachPeer(pair.host, "preview");
        const detachProvider = WalletDevMod.injectPlaygroundProvider({
          targetWindow,
          appName: props.projectName,
          transport: pair.client,
          id: "playground",
          name: "Playground Dev Wallet",
          rdns: "io.kadena.playground",
          installGlobal: true,
        });
        return () => {
          detachProvider();
          detachPeer();
          pair.host.close?.();
          pair.client.close?.();
        };
      },
      getVirtualNetwork: () => {
        const bindings: Record<string, string> = {};
        if (props.namespace) {
          bindings[props.projectName] = props.namespace;
        }
        const isLocal = props.isLocal !== false;
        const net = WasmMod.network(props.networkId, {
          ...(isLocal ? { url: PREVIEW_ORIGIN, local: true } : props.networkUrl ? { url: props.networkUrl } : {}),
          bindings,
        });
        return {
          network: net,
          networks: { [props.networkId]: net, ...(isLocal ? { local: net } : {}) },
          chains: props.chains.length > 0 ? props.chains : [0],
          namespace: props.namespace,
          accounts: props.accounts.map((a) => ({
            name: a.name,
            account: a.account,
            publicKey: a.public,
          })),
          onDeployed(cb) {
            deploySubscribers.add(cb);
            return () => {
              deploySubscribers.delete(cb);
            };
          },
        };
      },
    };
  }

  let buildReqId = 0;
  let debounceTimer: ReturnType<typeof setTimeout> | undefined;

  async function rebuildNow(): Promise<void> {
    const reqId = ++buildReqId;
    installHostSdk();
    setBuilding(true);
    const outcome = await bundleWorkspaceApp(props.files(), props.entry);
    if (reqId !== buildReqId) return;
    setBuilding(false);
    if (!outcome.ok) {
      setError(outcome.error);
      return;
    }
    setError(null);
    // Drop subscribers from the previous iframe instance before replacing srcDoc
    // so detached iframe Window/React trees are never retained in memory.
    deploySubscribers.clear();
    const isDark = document.documentElement.classList.contains("dark");
    setSrcDoc(buildSrcDoc(outcome.js, outcome.css, props.projectName, isDark));
  }

  createEffect(
    () => [props.entry, props.version, reloadTick()] as const,
    () => {
      clearTimeout(debounceTimer);
      debounceTimer = setTimeout(() => {
        void rebuildNow();
      }, 120);
    },
  );

  // Keep host SDK synchronized whenever the active network or chain list changes,
  // and reload the preview iframe when switching between networks so the dApp
  // re-binds its virtual network client to the new target.
  let prevNetKey: string | undefined;
  createEffect(
    () => [props.networkId, props.networkUrl ?? "", props.isLocal !== false] as const,
    ([id, url, local]) => {
      const nextKey = `${id}|${url}|${String(local)}`;
      installHostSdk();
      if (prevNetKey !== undefined && prevNetKey !== nextKey) {
        setReloadTick((n) => n + 1);
      }
      prevNetKey = nextKey;
    },
  );

  // Notify running dApp whenever Playground deploys contracts
  createEffect(
    () => props.deployVersion,
    (rev) => {
      if (rev <= 0) return;
      installHostSdk();
      for (const cb of [...deploySubscribers]) {
        try {
          cb({ revision: rev, modules: [] });
        } catch {
          // ignore subscriber errors
        }
      }
    },
  );

  onCleanup(() => {
    clearTimeout(debounceTimer);
    deploySubscribers.clear();
    setSrcDoc("");
    delete window.__PACT_PREVIEW_SDK__;
  });

  const hasLegacyWalletUi = (): boolean => {
    const files = props.files();
    const candidates = [files["src/App.tsx"], files["src/app/page.tsx"], files["src/main.ts"]];
    return candidates.some(
      (code) =>
        typeof code === "string" &&
        !code.includes("@pact-toolbox/wallet-ui") &&
        (code.includes("Choose a wallet") || code.includes("playgroundWallet()")),
    );
  };

  return (
    <div class={s.root}>
      <div class={s.bar}>
        <span class={s.urlPill} title={`Bundled from ${props.entry}`}>
          <Globe size={12} class={s.urlIcon} aria-hidden="true" />
          <span class={s.urlText}>{`preview://${props.projectName} · ${props.isLocal !== false ? "development" : props.networkUrl ? props.networkUrl.replace(/^https?:\/\//, "") : props.networkId}`}</span>
        </span>
        <div class={s.actions}>
          <Show when={props.onUpgradeTemplate !== undefined && hasLegacyWalletUi()}>
            <Button size="xs" variant="default" onPress={() => props.onUpgradeTemplate?.()}>
              Upgrade wallet UI
            </Button>
          </Show>
          <Show when={props.onDeploy !== undefined}>
            <Button size="xs" variant="secondary" onPress={() => props.onDeploy?.()}>
              <Rocket size={12} aria-hidden="true" />
              Deploy
            </Button>
          </Show>
          <IconButton
            label="Rebuild preview"
            size="xs"
            variant="ghost"
            isDisabled={building()}
            onPress={() => setReloadTick((n) => n + 1)}
          >
            <RefreshCw />
          </IconButton>
        </div>
      </div>

      <div class={s.stage}>
        <Show
          when={error() === null}
          fallback={
            <div class={s.overlay}>
              <Stack gap={2}>
                <InlineAlert tone="danger" title="Preview build failed">
                  <pre class={s.errPre}>{error() ?? ""}</pre>
                </InlineAlert>
                <Text as="p" size="xs" color="muted">
                  Fix the TypeScript/JSX error or run Deploy to regenerate src/pact/index.ts.
                </Text>
              </Stack>
            </div>
          }
        >
          <iframe
            title={`${props.projectName} live dApp preview`}
            class={s.frame}
            sandbox="allow-scripts allow-same-origin allow-forms allow-popups allow-popups-to-escape-sandbox"
            srcdoc={srcDoc()}
          />
        </Show>
      </div>
    </div>
  );
}
