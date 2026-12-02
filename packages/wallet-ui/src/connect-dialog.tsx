import {
  Badge,
  Stack,
  Text,
} from "@barqjs/arc";
import { For, Show, createEffect, createSignal } from "@barqjs/core";
import { AlertCircle } from "@barqjs/lucide/icons/alert-circle";
import { ArrowUpRight } from "@barqjs/lucide/icons/arrow-up-right";
import { Check } from "@barqjs/lucide/icons/check";
import { Copy } from "@barqjs/lucide/icons/copy";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { ShieldCheck } from "@barqjs/lucide/icons/shield-check";
import { X } from "@barqjs/lucide/icons/x";
import type { DetectedWallet, WalletKind, WalletRegistry } from "@pact-toolbox/wallet";

import { walletStyles } from "./styles.ts";
import type { WalletThemePresetName, WalletUiBranding, WalletUiTheme } from "./theme.ts";
import { WalletBrandIcon } from "./wallet-icons.tsx";

export interface ConnectDialogProps {
  readonly registry: WalletRegistry;
  readonly networkId: string;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onConnected?: (walletId: string) => void;
  /** Optional pairing URI (e.g. from WalletConnect `onDisplayUri`) shown for scanning/copying. */
  readonly pairingUri?: string | null;
  /** Optional branding, copy, and per-wallet icon/description overrides. */
  readonly branding?: WalletUiBranding;
  /** Optional theme preset or custom token overrides (applied by `mountConnectDialog`). */
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

const WALLET_DESCRIPTIONS: Readonly<Record<string, string>> = {
  playground: "Built-in Playground signer",
  dev: "Local development signer",
  ecko: "Browser extension wallet",
  chainweaver: "Kadena desktop wallet",
  walletconnect: "Scan QR with mobile wallet",
  magic: "Email & SpireKey login",
};

const KIND_FALLBACK: Record<WalletKind, string> = {
  injected: "Browser extension",
  local: "Local desktop app",
  remote: "Remote wallet",
  embedded: "Built-in local signer",
};

const INSTALL_URLS: Readonly<Record<string, string>> = {
  ecko: "https://wallet.ecko.finance/",
  chainweaver: "https://github.com/kadena-io/chainweaver/releases",
};

interface ConnectErrorState {
  readonly title: string;
  readonly detail: string;
  readonly kind: "network" | "rejected" | "locked" | "generic";
  readonly retryItem?: DetectedWallet;
}

function cleanErrorMessage(err: unknown): string {
  const raw = err instanceof Error ? err.message : String(err);
  return raw.replace(/^(?:[A-Za-z]*Error:\s*)+/, "").trim() || "Connection failed.";
}

function classifyConnectError(
  err: unknown,
  networkId: string,
  item?: DetectedWallet,
): ConnectErrorState {
  const walletName = item?.wallet.name ?? "Wallet";
  const detail = cleanErrorMessage(err);
  if (/network/i.test(detail)) {
    const enhanced =
      detail.toLowerCase() === "network invalid"
        ? `${walletName} is currently on a different network than "${networkId}". Switch networks inside ${walletName} and try again.`
        : detail;
    return {
      title: `Wrong network in ${walletName}`,
      detail: enhanced,
      kind: "network",
      ...(item !== undefined ? { retryItem: item } : {}),
    };
  }
  if (/reject|declin|cancel|denied/i.test(detail)) {
    return {
      title: "Connection cancelled",
      detail: `The connection request was rejected in ${walletName}.`,
      kind: "rejected",
      ...(item !== undefined ? { retryItem: item } : {}),
    };
  }
  if (/lock|unlock|password/i.test(detail)) {
    return {
      title: `${walletName} is locked`,
      detail: `Unlock ${walletName} in your browser and try connecting again.`,
      kind: "locked",
      ...(item !== undefined ? { retryItem: item } : {}),
    };
  }
  return {
    title: item ? `Couldn't connect to ${walletName}` : "Wallet detection failed",
    detail,
    kind: "generic",
    ...(item !== undefined ? { retryItem: item } : {}),
  };
}

/**
 * Ecosystem-grade wallet connect modal over a `WalletRegistry`: groups
 * installed/ready wallets ahead of installable ones, renders crisp brand
 * squircles, connects on whole-row click, and supports WalletConnect URIs.
 */
export function ConnectDialog(props: ConnectDialogProps) {
  const [detected, setDetected] = createSignal<readonly DetectedWallet[]>([]);
  const [detecting, setDetecting] = createSignal(false);
  const [connecting, setConnecting] = createSignal<string | null>(null);
  const [error, setError] = createSignal<ConnectErrorState | null>(null);
  const [copiedUri, setCopiedUri] = createSignal(false);
  let detectReqId = 0;

  createEffect(
    () => props.open,
    (isOpen) => {
      if (!isOpen) return;
      const onKeyDown = (e: KeyboardEvent) => {
        if (e.key === "Escape") {
          e.preventDefault();
          props.onOpenChange(false);
        }
      };
      if (typeof window !== "undefined") {
        window.addEventListener("keydown", onKeyDown);
      }
      const reqId = ++detectReqId;
      setError(null);
      setDetecting(true);
      void props.registry
        .detect()
        .then((list) => {
          if (reqId !== detectReqId) return;
          setDetected(list);
        })
        .catch((err: unknown) => {
          if (reqId !== detectReqId) return;
          setError(classifyConnectError(err, props.networkId));
        })
        .finally(() => {
          if (reqId === detectReqId) setDetecting(false);
        });
      return () => {
        if (typeof window !== "undefined") {
          window.removeEventListener("keydown", onKeyDown);
        }
      };
    },
  );

  const available = () => detected().filter((item) => item.available);
  const unavailable = () => detected().filter((item) => !item.available);
  const devWalletFallback = () =>
    available().find(
      (item) =>
        item.wallet.id === "playground" ||
        item.wallet.id === "dev" ||
        item.wallet.id === "dev-wallet" ||
        item.wallet.kind === "embedded",
    );

  function safeHttpUrl(raw: string | undefined): string | undefined {
    if (!raw) return undefined;
    try {
      const parsed = new URL(raw);
      return parsed.protocol === "https:" || parsed.protocol === "http:" ? parsed.href : undefined;
    } catch {
      return undefined;
    }
  }

  async function choose(item: DetectedWallet): Promise<void> {
    if (!item.available || connecting() !== null) return;
    setError(null);
    setConnecting(item.wallet.id);
    try {
      await props.registry.connect(item.wallet.id, props.networkId);
      props.onConnected?.(item.wallet.id);
      props.onOpenChange(false);
    } catch (err) {
      setError(classifyConnectError(err, props.networkId, item));
    } finally {
      setConnecting(null);
    }
  }

  function copyPairingUri(uri: string): void {
    void navigator.clipboard?.writeText(uri).catch(() => {});
    setCopiedUri(true);
    setTimeout(() => setCopiedUri(false), 1500);
  }

  function descriptionOf(item: DetectedWallet): string {
    return (
      props.branding?.walletDescriptions?.[item.wallet.id] ??
      WALLET_DESCRIPTIONS[item.wallet.id] ??
      KIND_FALLBACK[item.wallet.kind]
    );
  }

  function renderIcon(item: DetectedWallet) {
    const customIcon = () => props.branding?.walletIcons?.[item.wallet.id] ?? item.wallet.icon;
    return (
      <span class={walletStyles.walletTileIcon}>
        <Show
          when={customIcon()}
          fallback={<WalletBrandIcon id={item.wallet.id} size={36} />}
        >
          {(src) => (
            <img
              src={src()}
              alt=""
              aria-hidden="true"
              style={{ width: "100%", height: "100%", "object-fit": "cover" }}
            />
          )}
        </Show>
      </span>
    );
  }

  return (
    <Show when={props.open}>
      <div
        class={walletStyles.connectBackdrop}
        onClick={(e) => {
          if (e.target === e.currentTarget) props.onOpenChange(false);
        }}
      >
        <div
          role="dialog"
          aria-modal="true"
          aria-label={props.branding?.title ?? "Connect a wallet"}
          class={walletStyles.connectDialog}
          part="dialog"
        >
          <button
            type="button"
            aria-label="Close"
            class={walletStyles.connectCloseBtn}
            onClick={() => props.onOpenChange(false)}
          >
            <X size={16} aria-hidden="true" />
          </button>

          <Stack gap={3}>
            <div>
              <div class={walletStyles.connectHeaderRow}>
                <span class={walletStyles.connectBrandChip}>
                  <Show when={props.branding?.appIcon}>
                    {(icon) => (
                      <img
                        src={icon()}
                        alt=""
                        aria-hidden="true"
                        class={walletStyles.connectAppLogo}
                      />
                    )}
                  </Show>
                  <h2 class={walletStyles.connectTitle}>
                    {props.branding?.title ??
                      (props.branding?.appName ? `Connect to ${props.branding.appName}` : "Connect a wallet")}
                  </h2>
                </span>
                <Show when={props.branding?.showNetwork !== false}>
                  <Badge variant="secondary">{props.networkId}</Badge>
                </Show>
              </div>
              <p class={walletStyles.connectDescription}>
                {props.branding?.description ??
                  "Choose a wallet to sign Kadena transactions on this network."}
              </p>
            </div>

            <Stack gap={3}>
          <Show when={error()}>
            {(err) => {
              const fallbackDev = () =>
                err().kind === "network" &&
                err().retryItem?.wallet.id !== devWalletFallback()?.wallet.id
                  ? devWalletFallback()
                  : undefined;
              return (
                <div role="alert" class={walletStyles.connectErrorCard}>
                  <div class={walletStyles.connectErrorHead}>
                    <div class={walletStyles.connectErrorLeft}>
                      <AlertCircle size={16} class={walletStyles.connectErrorIcon} aria-hidden="true" />
                      <div>
                        <div class={walletStyles.connectErrorTitle}>{err().title}</div>
                        <p class={walletStyles.connectErrorBody}>{err().detail}</p>
                      </div>
                    </div>
                    <button
                      type="button"
                      aria-label="Dismiss error"
                      class={walletStyles.pickerIconBtn}
                      onClick={() => setError(null)}
                    >
                      <X size={14} aria-hidden="true" />
                    </button>
                  </div>
                  <Show when={err().retryItem !== undefined || fallbackDev() !== undefined}>
                    <div class={walletStyles.connectErrorActions}>
                      <Show when={err().retryItem}>
                        {(item) => (
                          <button
                            type="button"
                            class={walletStyles.connectErrorBtn}
                            disabled={connecting() !== null}
                            onClick={() => void choose(item())}
                          >
                            <RefreshCw size={12} aria-hidden="true" />
                            <span>Try again</span>
                          </button>
                        )}
                      </Show>
                      <Show when={fallbackDev()}>
                        {(devItem) => (
                          <button
                            type="button"
                            class={`${walletStyles.connectErrorBtn} ${walletStyles.connectErrorBtnPrimary}`}
                            disabled={connecting() !== null}
                            onClick={() => void choose(devItem())}
                          >
                            <span>{`Use ${devItem().wallet.name}`}</span>
                          </button>
                        )}
                      </Show>
                    </div>
                  </Show>
                </div>
              );
            }}
          </Show>

          <Show when={props.pairingUri}>
            {(uri) => (
              <Stack gap={1.5}>
                <span class={walletStyles.connectSectionLabel}>WalletConnect pairing</span>
                <div class={walletStyles.uriBox}>
                  <span>{uri()}</span>
                  <button
                    type="button"
                    aria-label="Copy pairing URI"
                    title="Copy pairing URI"
                    class={walletStyles.pickerIconBtn}
                    onClick={() => copyPairingUri(uri())}
                  >
                    {copiedUri() ? <Check size={14} /> : <Copy size={14} />}
                  </button>
                </div>
              </Stack>
            )}
          </Show>

          <Show
            when={!detecting()}
            fallback={
              <Text as="p" size="sm" color="muted">
                Detecting installed wallets…
              </Text>
            }
          >
            <Show
              when={detected().length > 0}
              fallback={
                <Text as="p" size="sm" color="muted">
                  No wallets registered.
                </Text>
              }
            >
              <Show when={available().length > 0}>
                <Stack gap={1.5}>
                  <span class={walletStyles.connectSectionLabel}>Installed &amp; ready</span>
                  <div class={walletStyles.walletTileList} role="list" aria-label="Available wallets">
                    <For each={available()}>
                      {(item) => (
                        <div role="listitem">
                          <button
                            type="button"
                            class={walletStyles.walletTile}
                            disabled={connecting() !== null}
                            onClick={() => void choose(item)}
                          >
                            <span class={walletStyles.walletTileLeft}>
                              {renderIcon(item)}
                              <span class={walletStyles.walletTileText}>
                                <span class={walletStyles.walletTileName}>{item.wallet.name}</span>
                                <span class={walletStyles.walletTileSub}>{descriptionOf(item)}</span>
                              </span>
                            </span>
                            <span class={walletStyles.readyPill}>
                              <span class={walletStyles.readyDot} aria-hidden="true" />
                              {connecting() === item.wallet.id
                                ? "Connecting…"
                                : item.wallet.kind === "injected"
                                  ? "Installed"
                                  : "Ready"}
                            </span>
                          </button>
                        </div>
                      )}
                    </For>
                  </div>
                </Stack>
              </Show>

              <Show when={unavailable().length > 0}>
                <Stack gap={1.5}>
                  <span class={walletStyles.connectSectionLabel}>More wallets</span>
                  <div class={walletStyles.walletTileList} role="list" aria-label="Other wallets">
                    <For each={unavailable()}>
                      {(item) => {
                        const installUrl = INSTALL_URLS[item.wallet.id];
                        return (
                          <div role="listitem" class={walletStyles.walletTileStatic}>
                            <span class={walletStyles.walletTileLeft}>
                              {renderIcon(item)}
                              <span class={walletStyles.walletTileText}>
                                <span class={walletStyles.walletTileName}>{item.wallet.name}</span>
                                <span class={walletStyles.walletTileSub}>{descriptionOf(item)}</span>
                              </span>
                            </span>
                            <Show
                              when={installUrl}
                              fallback={<Badge variant="outline">Not detected</Badge>}
                            >
                              {(href) => (
                                <a
                                  href={href()}
                                  target="_blank"
                                  rel="noreferrer"
                                  class={walletStyles.getPill}
                                >
                                  <span>Get</span>
                                  <ArrowUpRight size={12} aria-hidden="true" />
                                </a>
                              )}
                            </Show>
                          </div>
                        );
                      }}
                    </For>
                  </div>
                </Stack>
              </Show>
            </Show>
          </Show>

          <div class={walletStyles.connectFooter} part="footer">
            <span style={{ display: "inline-flex", "align-items": "center", gap: "6px" }}>
              <ShieldCheck size={14} aria-hidden="true" />
              <span>{props.branding?.disclaimer ?? "Signatures are verified locally in Rust"}</span>
            </span>
              <Show when={safeHttpUrl(props.branding?.learnMoreUrl)}>
                {(url) => (
                  <a
                    href={url()}
                    target="_blank"
                    rel="noreferrer"
                    class={walletStyles.installLink}
                  >
                    Learn more
                  </a>
                )}
              </Show>
            </div>
          </Stack>
          </Stack>
        </div>
      </div>
    </Show>
  );
}
