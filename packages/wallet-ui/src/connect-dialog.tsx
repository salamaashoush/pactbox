import {
  Badge,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  IconButton,
  InlineAlert,
  Stack,
  Text,
} from "@barqjs/arc";
import { For, Show, createEffect, createSignal } from "@barqjs/core";
import { ArrowUpRight } from "@barqjs/lucide/icons/arrow-up-right";
import { Check } from "@barqjs/lucide/icons/check";
import { Copy } from "@barqjs/lucide/icons/copy";
import { ShieldCheck } from "@barqjs/lucide/icons/shield-check";
import type { DetectedWallet, WalletKind, WalletRegistry } from "@pact-toolbox/wallet";

import { walletStyles } from "./styles.ts";
import { WalletBrandIcon } from "./wallet-icons.tsx";

export interface ConnectDialogProps {
  readonly registry: WalletRegistry;
  readonly networkId: string;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onConnected?: (walletId: string) => void;
  /** Optional pairing URI (e.g. from WalletConnect `onDisplayUri`) shown for scanning/copying. */
  readonly pairingUri?: string | null;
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

function descriptionOf(item: DetectedWallet): string {
  return WALLET_DESCRIPTIONS[item.wallet.id] ?? KIND_FALLBACK[item.wallet.kind];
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
  const [error, setError] = createSignal<string | null>(null);
  const [copiedUri, setCopiedUri] = createSignal(false);
  let detectReqId = 0;

  createEffect(
    () => props.open,
    (isOpen) => {
      if (!isOpen) return;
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
          setError(String(err).replace(/^Error: /, ""));
        })
        .finally(() => {
          if (reqId === detectReqId) setDetecting(false);
        });
    },
  );

  const available = () => detected().filter((item) => item.available);
  const unavailable = () => detected().filter((item) => !item.available);

  async function choose(item: DetectedWallet): Promise<void> {
    if (!item.available || connecting() !== null) return;
    setError(null);
    setConnecting(item.wallet.id);
    try {
      await props.registry.connect(item.wallet.id, props.networkId);
      props.onConnected?.(item.wallet.id);
      props.onOpenChange(false);
    } catch (err) {
      setError(String(err).replace(/^Error: /, ""));
    } finally {
      setConnecting(null);
    }
  }

  function copyPairingUri(uri: string): void {
    void navigator.clipboard?.writeText(uri).catch(() => {});
    setCopiedUri(true);
    setTimeout(() => setCopiedUri(false), 1500);
  }

  function renderIcon(item: DetectedWallet) {
    return (
      <span class={walletStyles.walletTileIcon}>
        <Show
          when={item.wallet.icon}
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
    <Dialog isOpen={props.open} onOpenChange={props.onOpenChange}>
      <DialogContent aria-label="Connect a wallet" class={walletStyles.connectDialog}>
        <DialogHeader>
          <div class={walletStyles.connectHeaderRow}>
            <DialogTitle>Connect a wallet</DialogTitle>
            <Badge variant="secondary">{props.networkId}</Badge>
          </div>
          <DialogDescription>
            Choose a wallet to sign Kadena transactions on this network.
          </DialogDescription>
        </DialogHeader>

        <Stack gap={3}>
          <Show when={error()}>
            {(message) => <InlineAlert tone="danger">{message()}</InlineAlert>}
          </Show>

          <Show when={props.pairingUri}>
            {(uri) => (
              <Stack gap={1.5}>
                <span class={walletStyles.connectSectionLabel}>WalletConnect pairing</span>
                <div class={walletStyles.uriBox}>
                  <span>{uri()}</span>
                  <IconButton
                    label="Copy pairing URI"
                    size="xs"
                    variant="ghost"
                    onPress={() => copyPairingUri(uri())}
                  >
                    {copiedUri() ? <Check /> : <Copy />}
                  </IconButton>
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
                        <button
                          type="button"
                          role="listitem"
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

          <div class={walletStyles.connectFooter}>
            <span style={{ display: "inline-flex", "align-items": "center", gap: "6px" }}>
              <ShieldCheck size={14} aria-hidden="true" />
              <span>Signatures are verified locally in Rust</span>
            </span>
          </div>
        </Stack>
      </DialogContent>
    </Dialog>
  );
}
