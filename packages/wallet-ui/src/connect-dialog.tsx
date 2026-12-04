import {
  Badge,
  Button,
  Code,
  CopyButton,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  EmptyState,
  Inline,
  InlineAlert,
  Link,
  List,
  ListItem,
  Stack,
  Status,
  Text,
} from "@barqjs/arc";
import { Show, createEffect, createSignal } from "@barqjs/core";
import { ArrowUpRight } from "@barqjs/lucide/icons/arrow-up-right";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { ShieldCheck } from "@barqjs/lucide/icons/shield-check";
import type { DetectedWallet, WalletKind } from "@pact-toolbox/wallet";

import type { ConnectDialogProps } from "./types.ts";
import { WalletBrandIcon } from "./wallet-icons.tsx";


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
 * The wallet connect dialog over a `WalletRegistry`: wallets that are ready
 * ahead of those to install, a row's action connects it, and a WalletConnect
 * pairing URI to copy when there is one.
 */
export function ConnectDialog(props: ConnectDialogProps) {
  const [detected, setDetected] = createSignal<readonly DetectedWallet[]>([]);
  const [detecting, setDetecting] = createSignal(false);
  const [connecting, setConnecting] = createSignal<string | null>(null);
  const [error, setError] = createSignal<ConnectErrorState | null>(null);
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
          setError(classifyConnectError(err, props.networkId));
        })
        .finally(() => {
          if (reqId === detectReqId) setDetecting(false);
        });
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

  function descriptionOf(item: DetectedWallet): string {
    return (
      props.branding?.walletDescriptions?.[item.wallet.id] ??
      WALLET_DESCRIPTIONS[item.wallet.id] ??
      KIND_FALLBACK[item.wallet.kind]
    );
  }

  function icon(item: DetectedWallet) {
    const custom = props.branding?.walletIcons?.[item.wallet.id] ?? item.wallet.icon;
    return custom === undefined ? (
      <WalletBrandIcon id={item.wallet.id} size={32} />
    ) : (
      <img src={custom} alt="" width={32} height={32} />
    );
  }

  function readyLabel(item: DetectedWallet): string {
    if (connecting() === item.wallet.id) return "Connecting…";
    return item.wallet.kind === "injected" ? "Installed" : "Ready";
  }

  function title(): string {
    if (props.branding?.title !== undefined) return props.branding.title;
    return props.branding?.appName ? `Connect to ${props.branding.appName}` : "Connect a wallet";
  }

  return (
    <Dialog isOpen={props.open} onOpenChange={props.onOpenChange}>
      <DialogContent>
        <DialogHeader>
          <Inline gap={2} align="center" justify="between">
            <Inline gap={2} align="center">
              <Show when={props.branding?.appIcon}>
                {(src) => <img src={src()} alt="" width={20} height={20} />}
              </Show>
              <DialogTitle>{title()}</DialogTitle>
            </Inline>
            <Show when={props.branding?.showNetwork !== false}>
              <Badge variant="secondary">{props.networkId}</Badge>
            </Show>
          </Inline>
          <DialogDescription>
            {props.branding?.description ?? "Choose a wallet to sign Kadena transactions on this network."}
          </DialogDescription>
        </DialogHeader>

        <Stack gap={3}>
          <Show when={error()}>
            {(err) => {
              const fallbackDev = () =>
                err().kind === "network" && err().retryItem?.wallet.id !== devWalletFallback()?.wallet.id
                  ? devWalletFallback()
                  : undefined;
              return (
                <InlineAlert
                  tone={err().kind === "rejected" ? "warning" : "danger"}
                  title={err().title}
                  onDismiss={() => setError(null)}
                  actions={
                    <Inline gap={2}>
                      <Show when={err().retryItem}>
                        {(item) => (
                          <Button
                            size="sm"
                            variant="outline"
                            isDisabled={connecting() !== null}
                            onPress={() => void choose(item())}
                          >
                            <RefreshCw aria-hidden="true" />
                            Try again
                          </Button>
                        )}
                      </Show>
                      <Show when={fallbackDev()}>
                        {(devItem) => (
                          <Button size="sm" isDisabled={connecting() !== null} onPress={() => void choose(devItem())}>
                            {`Use ${devItem().wallet.name}`}
                          </Button>
                        )}
                      </Show>
                    </Inline>
                  }
                >
                  {err().detail}
                </InlineAlert>
              );
            }}
          </Show>

          <Show when={props.pairingUri}>
            {(uri) => (
              <Stack gap={1}>
                <Text as="span" size="xs" color="muted">
                  WalletConnect pairing
                </Text>
                <Inline gap={1} align="center">
                  <Code>{uri()}</Code>
                  <CopyButton value={uri()} label="Copy pairing URI" />
                </Inline>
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
              fallback={<EmptyState placement="section" heading="No wallets registered" />}
            >
              <Show when={available().length > 0}>
                <List
                  aria-label="Installed and ready"
                  items={available()}
                  getKey={(item) => item.wallet.id}
                  getTextValue={(item) => item.wallet.name}
                  disabledKeys={connecting() === null ? [] : available().map((item) => item.wallet.id)}
                  onAction={(key) => {
                    const item = available().find((i) => i.wallet.id === key);
                    if (item !== undefined) void choose(item);
                  }}
                  section={() => ({ id: "ready", label: "Installed and ready" })}
                >
                  {(item) => (
                    <ListItem
                      title={item.wallet.name}
                      description={descriptionOf(item)}
                      media={icon(item)}
                      mediaVariant="image"
                      meta={<Status tone="success">{readyLabel(item)}</Status>}
                    />
                  )}
                </List>
              </Show>

              <Show when={unavailable().length > 0}>
                <List
                  aria-label="More wallets"
                  items={unavailable()}
                  getKey={(item) => item.wallet.id}
                  getTextValue={(item) => item.wallet.name}
                  section={() => ({ id: "more", label: "More wallets" })}
                >
                  {(item) => (
                    <ListItem
                      title={item.wallet.name}
                      description={descriptionOf(item)}
                      media={icon(item)}
                      mediaVariant="image"
                      actions={
                        <Show
                          when={INSTALL_URLS[item.wallet.id]}
                          fallback={<Badge variant="outline">Not detected</Badge>}
                        >
                          {(href) => (
                            <Button size="sm" variant="outline" href={href()} target="_blank" rel="noreferrer">
                              Get
                              <ArrowUpRight aria-hidden="true" />
                            </Button>
                          )}
                        </Show>
                      }
                    />
                  )}
                </List>
              </Show>
            </Show>
          </Show>

          <Inline gap={1.5} align="center">
            <ShieldCheck size={14} aria-hidden="true" />
            <Text as="span" size="xs" color="muted">
              {props.branding?.disclaimer ?? "Signatures are verified locally in Rust"}
            </Text>
            <Show when={safeHttpUrl(props.branding?.learnMoreUrl)}>
              {(url) => <Link href={url()}>Learn more</Link>}
            </Show>
          </Inline>
        </Stack>
      </DialogContent>
    </Dialog>
  );
}
