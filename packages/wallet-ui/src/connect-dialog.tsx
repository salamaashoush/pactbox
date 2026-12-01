import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  IconButton,
  Inline,
  InlineAlert,
  List,
  ListItem,
  Stack,
  StatusIcon,
  Text,
} from "@barqjs/arc";
import { Show, createEffect, createSignal } from "@barqjs/core";
import { Check } from "@barqjs/lucide/icons/check";
import { Copy } from "@barqjs/lucide/icons/copy";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
import type { DetectedWallet, WalletKind, WalletRegistry } from "@pact-toolbox/wallet";

import { walletStyles } from "./styles.ts";

export interface ConnectDialogProps {
  readonly registry: WalletRegistry;
  readonly networkId: string;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onConnected?: (walletId: string) => void;
  /** Optional pairing URI (e.g. from WalletConnect `onDisplayUri`) shown for scanning/copying. */
  readonly pairingUri?: string | null;
}

const KIND_LABELS: Record<WalletKind, string> = {
  injected: "Browser extension",
  local: "Local app",
  remote: "Remote wallet",
  embedded: "Development wallet",
};

const INSTALL_URLS: Readonly<Record<string, string>> = {
  ecko: "https://wallet.ecko.finance/",
  chainweaver: "https://github.com/kadena-io/chainweaver/releases",
};

/**
 * Wallet connect dialog over a `WalletRegistry`: detects available adapters,
 * shows their availability and icons, connects on `networkId`, and reports wallet errors.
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

  return (
    <Dialog isOpen={props.open} onOpenChange={props.onOpenChange}>
      <DialogContent aria-label="Connect wallet">
        <DialogHeader>
          <DialogTitle>Connect wallet</DialogTitle>
          <DialogDescription>
            {`Choose a wallet for ${props.networkId}.`}
          </DialogDescription>
        </DialogHeader>
        <Stack gap={2}>
          <Show when={error()}>
            {(message) => <InlineAlert tone="danger">{message()}</InlineAlert>}
          </Show>
          <Show when={props.pairingUri}>
            {(uri) => (
              <Stack gap={1}>
                <Text as="span" size="xs" color="muted">
                  Copy this pairing URI into your WalletConnect wallet:
                </Text>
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
                Detecting wallets…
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
              <List
                aria-label="Available wallets"
                items={detected()}
                getKey={(item: DetectedWallet) => item.wallet.id}
                getTextValue={(item: DetectedWallet) => item.wallet.name}
                selectionMode="none"
                divided
              >
                {(item: DetectedWallet) => {
                  const installUrl = INSTALL_URLS[item.wallet.id];
                  return (
                    <ListItem
                      size="sm"
                      media={
                        <StatusIcon
                          kind={item.available ? "success" : "skipped"}
                          label={item.available ? "available" : "not detected"}
                        />
                      }
                      title={
                        <Inline gap={1.5} wrap={false}>
                          <Show
                            when={item.wallet.icon}
                            fallback={<WalletIcon aria-hidden="true" />}
                          >
                            {(src) => (
                              <img
                                src={src()}
                                alt=""
                                aria-hidden="true"
                                class={walletStyles.walletIconImg}
                              />
                            )}
                          </Show>
                          <Text as="span" size="sm" lines={1}>
                            {item.wallet.name}
                          </Text>
                        </Inline>
                      }
                      description={
                        <Text as="span" size="xs" color="muted">
                          {item.available
                            ? KIND_LABELS[item.wallet.kind]
                            : `${KIND_LABELS[item.wallet.kind]} · not detected`}
                        </Text>
                      }
                      actions={
                        item.available ? (
                          <Button
                            size="xs"
                            variant="primary"
                            isDisabled={connecting() !== null}
                            onPress={() => void choose(item)}
                          >
                            {connecting() === item.wallet.id ? "Connecting…" : "Connect"}
                          </Button>
                        ) : installUrl ? (
                          <a
                            href={installUrl}
                            target="_blank"
                            rel="noreferrer"
                            class={walletStyles.installLink}
                          >
                            Install
                          </a>
                        ) : (
                          <Button size="xs" variant="ghost" isDisabled>
                            Unavailable
                          </Button>
                        )
                      }
                    />
                  );
                }}
              </List>
            </Show>
          </Show>
        </Stack>
      </DialogContent>
    </Dialog>
  );
}
